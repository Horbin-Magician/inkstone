//! Inline editing controls for the properties sidebar.
use super::ui::{icon, tool};
use super::*;
use crate::theme::MIN_UI_FONT_SIZE;
use gpui_component::date_picker::DatePicker;
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use gpui_component::{Disableable, button::*};

impl Workspace {
    pub(super) fn inline_property_editor(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = crate::theme::palette(self.ui.prefs.light);
        let kind = self.effective_property_kind(cx);
        let key = self.ui.property_key.read(cx).value();
        div()
            .id("inline-property-editor")
            .debug_selector(|| "inline-property-editor".into())
            .track_focus(&self.ui.property_focus)
            .when(
                !self.ui.property_details
                    && !matches!(
                        kind,
                        inkstone_core::properties::Kind::Date
                            | inkstone_core::properties::Kind::DateTime
                    ),
                |s| {
                    s.on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        if this.ui.property_error.is_empty() {
                            this.end_property_edit();
                            cx.notify();
                        }
                    }))
                },
            )
            .on_action(
                cx.listener(|this, _: &gpui_component::input::Escape, w, cx| {
                    this.end_property_edit();
                    this.ui.workspace_focus.focus(w, cx);
                    cx.notify();
                }),
            )
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .my_1()
            .rounded(px(8.))
            .bg(colors.surface)
            .border_1()
            .border_color(colors.border)
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .whitespace_normal()
                            .font_weight(FontWeight::MEDIUM)
                            .child(if self.ui.property_details {
                                "属性设置".into()
                            } else if key.as_ref() == inkstone_core::properties::RATING {
                                "评级".into()
                            } else {
                                key.clone()
                            }),
                    )
                    .when(!self.ui.property_details, |bar| {
                        bar.child(
                            tool("property-settings", "settings", "编辑属性名和类型").on_click(
                                cx.listener(|this, _, w, cx| {
                                    this.ui.property_details = true;
                                    this.ui.property_key.update(cx, |s, cx| s.focus(w, cx));
                                    cx.notify();
                                }),
                            ),
                        )
                    })
                    .child(
                        Button::new("finish-property")
                            .compact()
                            .ghost()
                            .label("完成")
                            .text_color(colors.accent)
                            .on_click(cx.listener(|this, _, w, cx| this.save_property(w, cx))),
                    ),
            )
            .when(self.ui.property_details, |s| {
                s.child(Input::new(&self.ui.property_key))
                    .child(self.property_type_control(cx))
            })
            .when(
                matches!(
                    kind,
                    inkstone_core::properties::Kind::Date
                        | inkstone_core::properties::Kind::DateTime
                ),
                |s| {
                    let i = usize::from(kind == inkstone_core::properties::Kind::DateTime);
                    s.child(
                        DatePicker::new(&self.ui.property_dates[i])
                            .placeholder("选择日期")
                            .cleanable(true),
                    )
                },
            )
            .when(
                !matches!(
                    kind,
                    inkstone_core::properties::Kind::Checkbox
                        | inkstone_core::properties::Kind::List
                        | inkstone_core::properties::Kind::Date
                        | inkstone_core::properties::Kind::DateTime
                ),
                |s| {
                    if key.as_ref() != inkstone_core::properties::RATING {
                        return s.child(Input::new(&self.ui.property_value));
                    }
                    let units = inkstone_core::properties::rating_units(
                        &self.ui.property_value.read(cx).value(),
                    )
                    .unwrap_or(0);
                    let weak = cx.weak_entity();
                    s.child(div().flex().items_center().flex_wrap().gap_2().child(
                        star_picker::StarPicker::new(
                            "property-stars",
                            units,
                            26.,
                            move |value, window, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    this.ui.property_value.update(cx, |input, cx| {
                                        input.set_value(
                                            (f32::from(value) / 2.).to_string(),
                                            window,
                                            cx,
                                        )
                                    });
                                    this.autosave_property(window, cx);
                                    cx.notify();
                                });
                            },
                        ),
                    ))
                },
            )
            .when(kind == inkstone_core::properties::Kind::List, |s| {
                s.child(self.property_list_control(cx))
            })
            .when(!self.ui.property_error.is_empty(), |s| {
                s.child(
                    div()
                        .text_size(px(MIN_UI_FONT_SIZE))
                        .text_color(crate::theme::palette(self.ui.prefs.light).danger)
                        .whitespace_normal()
                        .child(self.ui.property_error.clone()),
                )
            })
            .when(kind == inkstone_core::properties::Kind::Checkbox, |s| {
                s.child(
                    super::settings_ui::setting_switch("property-checkbox")
                        .accessibility_label(self.ui.property_key.read(cx).value().to_string())
                        .checked(self.ui.property_value.read(cx).value().as_ref() == "true")
                        .on_click(cx.listener(|this, checked: &bool, w, cx| {
                            this.ui
                                .property_value
                                .update(cx, |s, cx| s.set_value(checked.to_string(), w, cx));
                            this.autosave_property(w, cx);
                        })),
                )
            })
            .into_any_element()
    }

    fn property_list_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let items = match self.property_list_values(cx) {
            Ok(items) => items,
            Err(error) => {
                return div()
                    .child(Input::new(&self.ui.property_value))
                    .child(div().text_size(px(MIN_UI_FONT_SIZE)).child(error))
                    .into_any_element();
            }
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id("property-list-items")
                    .max_h(px(180.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(items.into_iter().enumerate().map(|(i, value)| {
                        let colors = crate::theme::palette(self.ui.prefs.light);
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_2p5()
                            .py_0p5()
                            .rounded_full()
                            .bg(colors.accent_tint)
                            .border_1()
                            .border_color(colors.border)
                            .child(div().min_w_0().whitespace_normal().child(value.clone()))
                            .child(
                                Button::new(("remove-property-item", i))
                                    .accessibility_label(format!("移除列表项目 {value}"))
                                    .ghost()
                                    .compact()
                                    .icon(icon("x"))
                                    .tooltip("移除此项目")
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.remove_property_list_item(i, w, cx);
                                        this.autosave_property(w, cx);
                                    })),
                            )
                    })),
            )
            .child(Input::new(&self.ui.property_list_entry))
            .into_any_element()
    }
    fn property_type_control(&self, cx: &mut Context<Self>) -> AnyElement {
        use inkstone_core::properties::Kind;
        let reserved = matches!(
            self.ui.property_key.read(cx).value().as_ref(),
            "aliases" | "cssclasses" | inkstone_core::properties::RATING
        );
        let kind = self.effective_property_kind(cx);
        let weak = cx.entity().downgrade();
        div()
            .flex()
            .items_center()
            .justify_between()
            .text_color(crate::theme::palette(self.ui.prefs.light).muted)
            .child("类型")
            .child(
                Button::new("property-type")
                    .compact()
                    .label(kind.label())
                    .disabled(reserved)
                    .dropdown_menu(move |mut menu, _, _| {
                        for choice in [
                            Kind::Text,
                            Kind::List,
                            Kind::Number,
                            Kind::Checkbox,
                            Kind::Date,
                            Kind::DateTime,
                        ] {
                            let weak = weak.clone();
                            menu = menu.item(
                                PopupMenuItem::new(choice.label())
                                    .checked(kind == choice)
                                    .on_click(move |_, w, cx| {
                                        let _ = weak.update(cx, |this, cx| {
                                            this.change_property_kind(choice, w, cx);
                                            this.autosave_property(w, cx);
                                        });
                                    }),
                            );
                        }
                        menu
                    }),
            )
            .into_any_element()
    }
}
