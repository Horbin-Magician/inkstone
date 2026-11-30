//! A controlled five-star picker. Only hover and focus belong to the control.
use super::*;
use gpui_component::{ActiveTheme, Icon, IconName, tooltip::Tooltip};
use std::rc::Rc;

actions!(rating_picker, [Increase, Decrease, Clear, Maximum]);

pub(crate) fn init(cx: &mut App) {
    let context = Some("StarPicker");
    cx.bind_keys([
        KeyBinding::new("right", Increase, context),
        KeyBinding::new("up", Increase, context),
        KeyBinding::new("left", Decrease, context),
        KeyBinding::new("down", Decrease, context),
        KeyBinding::new("home", Clear, context),
        KeyBinding::new("delete", Clear, context),
        KeyBinding::new("backspace", Clear, context),
        KeyBinding::new("end", Maximum, context),
    ]);
}

type ChangeRating = Rc<dyn Fn(u8, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub(super) struct StarPicker {
    id: SharedString,
    units: u8,
    star_width: f32,
    on_change: ChangeRating,
}

impl StarPicker {
    pub fn new(
        id: impl Into<SharedString>,
        units: u8,
        star_width: f32,
        on_change: impl Fn(u8, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            units,
            star_width,
            on_change: Rc::new(on_change),
        }
    }
}

impl RenderOnce for StarPicker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let hover =
            window.use_keyed_state((ElementId::from(self.id.clone()), "hover"), cx, |_, _| {
                None::<u8>
            });
        let focus = window
            .use_keyed_state((ElementId::from(self.id.clone()), "focus"), cx, |_, cx| {
                cx.focus_handle()
            })
            .read(cx)
            .clone();
        let value = self.units;
        let shown = hover.read(cx).unwrap_or(value);
        let width = px(self.star_width);
        let size = width - px(2.);
        let muted = cx.theme().muted_foreground;
        let gold = cx.theme().warning;
        let ring = cx.theme().ring;
        let change = self.on_change;
        let adjust = |next: u8| {
            let change = change.clone();
            let hover = hover.clone();
            move |window: &mut Window, cx: &mut App| {
                hover.update(cx, |v, cx| {
                    *v = None;
                    cx.notify();
                });
                if next != value {
                    change(next, window, cx);
                }
                cx.stop_propagation();
            }
        };
        let more = adjust((value + 1).min(10));
        let less = adjust(value.saturating_sub(1));
        let clear = adjust(0);
        let maximum = adjust(10);
        let mut row = div()
            .id(self.id.clone())
            .debug_selector({
                let id = self.id.clone();
                move || id.to_string()
            })
            .flex()
            .items_center()
            .flex_none()
            .h(px(26.))
            .rounded(px(4.))
            .track_focus(&focus)
            .tab_stop(true)
            .role(gpui::accesskit::Role::Slider)
            .aria_label("评级")
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(5.)
            .aria_numeric_value_step(0.5)
            .aria_numeric_value(f64::from(value) / 2.)
            .focus_visible(move |s| s.bg(ring.opacity(0.18)))
            .on_hover({
                let hover = hover.clone();
                move |inside, _, cx| {
                    if !inside && hover.read(cx).is_some() {
                        hover.update(cx, |v, cx| {
                            *v = None;
                            cx.notify();
                        });
                    }
                }
            })
            .key_context("StarPicker")
            .on_action(move |_: &Increase, w, cx| more(w, cx))
            .on_action(move |_: &Decrease, w, cx| less(w, cx))
            .on_action(move |_: &Clear, w, cx| clear(w, cx))
            .on_action(move |_: &Maximum, w, cx| maximum(w, cx));
        let target = |units: u8| {
            let change = change.clone();
            let hover = hover.clone();
            let focus = focus.clone();
            div()
                .id(units as usize)
                .h_full()
                .cursor_pointer()
                .tooltip(move |window, cx| {
                    let label = if units == 0 {
                        "清除评级".to_owned()
                    } else {
                        format!("{} 星", f32::from(units) / 2.)
                    };
                    Tooltip::new(label).build(window, cx)
                })
                .on_mouse_move(move |_, _, cx| {
                    if *hover.read(cx) != Some(units) {
                        hover.update(cx, |v, cx| {
                            *v = Some(units);
                            cx.notify();
                        });
                    }
                })
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    window.focus(&focus, cx);
                    if units != value {
                        change(units, window, cx);
                    }
                })
        };
        for star in 0..5 {
            let fill = shown.saturating_sub(star * 2).min(2);
            let glyph = div()
                .relative()
                .size(size)
                .text_color(muted)
                .child(Icon::new(IconName::Star).size(size))
                .when(fill > 0, |s| {
                    s.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .h(size)
                            .w(size * (f32::from(fill) / 2.))
                            .overflow_hidden()
                            .text_color(gold)
                            .child(Icon::new(IconName::StarFill).size(size).flex_none()),
                    )
                });
            row = row.child(
                div()
                    .relative()
                    .flex_none()
                    .w(width)
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(glyph)
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .child(target(star * 2 + 1).w(width / 2.))
                            .child(target(star * 2 + 2).w(width / 2.)),
                    ),
            );
        }
        row.child(
            target(0)
                .w(width)
                .flex()
                .items_center()
                .justify_center()
                .text_color(muted)
                .when(value > 0, |s| s.child(super::ui::icon("x").size(px(12.)))),
        )
    }
}
