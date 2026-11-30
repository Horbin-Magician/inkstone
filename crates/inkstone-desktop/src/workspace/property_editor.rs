//! Inline editing controls for the properties sidebar.
use super::ui::icon;
use super::*;
use crate::theme::MIN_UI_FONT_SIZE;
use gpui_component::date_picker::DatePicker;
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use gpui_component::{Disableable, button::*};

impl Workspace {
    pub(super) fn inline_property_editor(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("inline-property-editor")
            .debug_selector(|| "inline-property-editor".into())
            .track_focus(&self.ui.property_focus)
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
            .py_2()
            .min_w_0()
            .child(Input::new(&self.ui.property_key))
            .when(
                matches!(
                    self.effective_property_kind(cx),
                    inkstone_core::properties::Kind::Date
                        | inkstone_core::properties::Kind::DateTime
                ),
                |s| {
                    let i = usize::from(
                        self.effective_property_kind(cx)
                            == inkstone_core::properties::Kind::DateTime,
                    );
                    s.child(
                        DatePicker::new(&self.ui.property_dates[i])
                            .placeholder("选择日期")
                            .cleanable(true),
                    )
                },
            )
            .when(
                !matches!(
                    self.effective_property_kind(cx),
                    inkstone_core::properties::Kind::Checkbox
                        | inkstone_core::properties::Kind::List
                ),
                |s| {
                    if self.ui.property_key.read(cx).value().as_ref()
                        != inkstone_core::properties::RATING
                    {
                        return s.child(Input::new(&self.ui.property_value));
                    }
                    let units = inkstone_core::properties::rating_units(
                        &self.ui.property_value.read(cx).value(),
                    )
                    .unwrap_or(0);
                    let weak = cx.weak_entity();
                    s.child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap_2()
                            .child(star_picker::StarPicker::new(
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
                                        this.ui.property_error.clear();
                                        cx.notify();
                                    });
                                },
                            ))
                            .child(div().w(px(72.)).child(Input::new(&self.ui.property_value))),
                    )
                },
            )
            .when(
                self.effective_property_kind(cx) == inkstone_core::properties::Kind::List,
                |s| s.child(self.property_list_control(cx)),
            )
            .when(!self.ui.property_error.is_empty(), |s| {
                s.child(
                    div()
                        .text_size(px(MIN_UI_FONT_SIZE))
                        .text_color(crate::theme::palette(self.ui.prefs.light).danger)
                        .whitespace_normal()
                        .child(self.ui.property_error.clone()),
                )
            })
            .child(self.property_type_control(cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(
                        Button::new("save-property")
                            .compact()
                            .primary()
                            .label("保存")
                            .on_click(cx.listener(|this, _, w, cx| this.save_property(w, cx))),
                    )
                    .child(
                        Button::new("cancel-property")
                            .compact()
                            .label("取消")
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.end_property_edit();
                                this.ui.workspace_focus.focus(w, cx);
                                cx.notify();
                            })),
                    )
                    .when(self.ui.property_original.is_some(), |s| {
                        s.child(
                            Button::new("delete-property")
                                .compact()
                                .ghost()
                                .label("删除")
                                .on_click(
                                    cx.listener(|this, _, w, cx| this.delete_property(w, cx)),
                                ),
                        )
                    }),
            )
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
                                        this.remove_property_list_item(i, w, cx)
                                    })),
                            )
                    })),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.ui.property_list_entry)),
                    )
                    .child(
                        Button::new("add-property-item")
                            .label("添加")
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.add_property_list_item(w, cx);
                            })),
                    ),
            )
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
            .gap_3()
            .child("属性类型")
            .child(
                Button::new("property-type")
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
                                        });
                                    }),
                            );
                        }
                        menu
                    }),
            )
            .when(kind == Kind::Checkbox, |s| {
                s.child(
                    super::settings_ui::setting_switch("property-checkbox")
                        .accessibility_label(format!(
                            "属性 {}",
                            self.ui.property_key.read(cx).value()
                        ))
                        .checked(self.ui.property_value.read(cx).value().as_ref() == "true")
                        .on_click(cx.listener(|this, checked: &bool, w, cx| {
                            this.ui.property_error.clear();
                            this.ui
                                .property_value
                                .update(cx, |s, cx| s.set_value(checked.to_string(), w, cx));
                            cx.notify();
                        })),
                )
            })
            .into_any_element()
    }
}
