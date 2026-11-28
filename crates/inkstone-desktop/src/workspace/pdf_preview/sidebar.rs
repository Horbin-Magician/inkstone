use super::*;

#[derive(Clone, Copy, PartialEq, Default)]
pub(super) enum SidebarTab {
    #[default]
    Thumbnails,
    Outline,
    Marks,
}

type Thumbnail = Option<Result<Arc<RenderImage>, String>>;

#[derive(Default)]
pub(super) struct Sidebar {
    pub(super) open: bool,
    tab: SidebarTab,
    outline_requested: bool,
    pub(super) outline: Option<Vec<(String, i32)>>,
    scroll: UniformListScrollHandle,
    pub(super) thumbnails: BTreeMap<i32, Thumbnail>,
}

pub(super) fn read_outline(doc: &PdfDocument<'_>) -> Vec<(String, i32)> {
    let count = doc.pages().len();
    doc.bookmarks()
        .iter()
        .filter_map(|bookmark| {
            let index = bookmark
                .destination()
                .and_then(|d| d.page_index().ok())
                .or_else(|| {
                    bookmark
                        .action()?
                        .as_local_destination_action()?
                        .destination()
                        .ok()?
                        .page_index()
                        .ok()
                })?;
            (0..count)
                .contains(&index)
                .then_some((bookmark.title()?, index))
        })
        .collect()
}

impl Sidebar {
    pub(super) fn clear(&mut self, cx: &mut App) {
        for (_, value) in std::mem::take(&mut self.thumbnails) {
            if let Some(Ok(image)) = value {
                cx.drop_image(image, None);
            }
        }
    }
}

impl Reader {
    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_open = true;
        self.query.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        cx.notify();
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_open = false;
        self.query
            .update(cx, |input, cx| input.set_value("", window, cx));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn reveal_thumbnail(&self) {
        if self.sidebar.open && self.sidebar.tab == SidebarTab::Thumbnails && self.count > 0 {
            self.sidebar
                .scroll
                .scroll_to_item(self.page as usize, ScrollStrategy::Nearest);
        }
    }

    pub(super) fn sidebar_view(&self, cx: &mut Context<Self>) -> Div {
        let palette = crate::theme::palette(!Theme::global(cx).is_dark());
        let mut tabs = div()
            .flex()
            .gap_1()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(palette.border);
        for (id, label, tab) in [
            ("pdf-thumbnails", "缩略图", SidebarTab::Thumbnails),
            ("pdf-outline", "目录", SidebarTab::Outline),
            ("pdf-mark-list", "标记", SidebarTab::Marks),
        ] {
            tabs = tabs.child(
                markup_ui::action(id, label)
                    .selected(self.sidebar.tab == tab)
                    .toggled(self.sidebar.tab == tab)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sidebar.tab = tab;
                        if tab == SidebarTab::Outline && !this.sidebar.outline_requested {
                            this.sidebar.outline_requested = true;
                            let _ = this.requests.send(Command::Outline);
                        }
                        this.reveal_thumbnail();
                        cx.notify();
                    })),
            );
        }
        let panel = div()
            .flex()
            .flex_col()
            .w(px(188.))
            .min_h_0()
            .flex_shrink_0()
            .border_r_1()
            .bg(palette.surface)
            .border_color(palette.border)
            .child(tabs);
        match self.sidebar.tab {
            SidebarTab::Marks => panel.child(self.markup_list(cx)),
            SidebarTab::Outline => {
                let mut outline = div()
                    .id("pdf-outline-list")
                    .overflow_y_scroll()
                    .min_h_0()
                    .px_2();
                if let Some(entries) = &self.sidebar.outline {
                    if entries.is_empty() {
                        outline = outline.child("此 PDF 没有目录");
                    }
                    for (i, (title, page)) in entries.iter().enumerate() {
                        let index = *page;
                        outline = outline.child(
                            div()
                                .id(("outline", i))
                                .cursor_pointer()
                                .rounded_md()
                                .px_2()
                                .py_1()
                                .hover(move |el| el.bg(palette.hover))
                                .child(title.clone())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.navigate(index);
                                    cx.notify();
                                })),
                        );
                    }
                } else {
                    outline = outline.child("正在加载目录…");
                }
                panel.child(outline)
            }
            SidebarTab::Thumbnails => panel.child(
                uniform_list(
                    "pdf-thumbnail-list",
                    self.count as usize,
                    cx.processor(move |this, range: Range<usize>, _, cx| {
                        // GPUI also measures a single row before requesting the visible range.
                        if range != (0..1) {
                            this.sidebar.thumbnails.retain(|page, slot| {
                                if *page == 0 || range.contains(&(*page as usize)) {
                                    return true;
                                }
                                if let Some(Ok(image)) = slot {
                                    cx.drop_image(image.clone(), None);
                                }
                                false
                            });
                        }
                        range
                            .map(|i| {
                                let page = i as i32;
                                let slot =
                                    this.sidebar.thumbnails.entry(page).or_insert_with(|| {
                                        let _ = this.requests.send(Command::Thumbnail(page));
                                        None
                                    });
                                let mut preview = div()
                                    .h(px(100.))
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .justify_center();
                                match slot {
                                    Some(Ok(image)) => {
                                        preview = preview.child(
                                            img(image.clone())
                                                .size_full()
                                                .object_fit(ObjectFit::Contain),
                                        )
                                    }
                                    Some(Err(_)) => preview = preview.child("预览失败"),
                                    None => {}
                                }
                                div()
                                    .id(("thumbnail", i))
                                    .debug_selector(move || format!("pdf-thumbnail-{i}"))
                                    .h(px(130.))
                                    .px_2()
                                    .py_1()
                                    .mx_2()
                                    .rounded_md()
                                    .hover(move |el| el.bg(palette.hover))
                                    .cursor_pointer()
                                    .child(preview)
                                    .child(div().text_center().child(format!("第 {} 页", i + 1)))
                                    .when(this.page == page, |el| {
                                        el.bg(palette.accent_tint).text_color(palette.accent)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.navigate(page);
                                        cx.notify();
                                    }))
                            })
                            .collect()
                    }),
                )
                .track_scroll(&self.sidebar.scroll)
                .flex_1()
                .min_h_0(),
            ),
        }
    }
}
