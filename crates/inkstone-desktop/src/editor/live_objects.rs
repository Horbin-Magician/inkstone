use super::*;
use inkstone_core::{
    preview::{Fragment, Role},
    rendering::ReadingDocument,
};
use std::ops::Range;

#[derive(Clone)]
pub(super) struct Widget {
    pub source: Range<usize>,
    block: bool,
    role: Role,
    numbers: std::collections::BTreeMap<String, usize>,
    targets: Vec<(usize, PathBuf, usize)>,
    formula: Option<(inkstone_core::graphics::Kind, String)>,
    measured: Option<crate::native_graphics::MeasuredGraphic>,
    graphic: Option<crate::native_graphics::GraphicResult>,
    graphic_source: Option<SharedString>,
    raster_light: bool,
    raster_font: f32,
    raster_dpi: f32,
    pub width: f32,
    pub height: f32,
    view: Entity<TextViewState>,
    document: Arc<ReadingDocument>,
    _observer: Rc<Subscription>,
}

impl EditorPane {
    pub(super) fn install_live_objects(
        &mut self,
        fragments: Vec<(Fragment, Option<crate::native_graphics::MeasuredGraphic>)>,
        cx: &mut Context<Self>,
    ) {
        let service = crate::native_graphics::Service::get(cx);
        let mut old = std::mem::take(&mut self.live_objects);
        self.live_objects = fragments
            .into_iter()
            .map(
                |(
                    Fragment {
                        candidate,
                        document,
                        numbers,
                        targets,
                        graphic,
                    },
                    measured,
                )| {
                    let previous = old
                        .iter()
                        .position(|w| {
                            w.document.markdown == document.markdown
                                && w.block == candidate.block
                                && w.role == candidate.role
                        })
                        .map(|i| old.remove(i));
                    let reuse_geometry = previous.as_ref().is_some_and(|w| {
                        let same_measure = match (&w.measured, &measured) {
                            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
                            (None, None) => true,
                            _ => false,
                        };
                        // Reparsing an unchanged formula can rebuild the measurement
                        // pointer. Keep the laid-out width and baseline height.
                        same_measure
                            || (w.formula.is_some()
                                && w.formula == graphic
                                && measured.as_ref().is_some_and(|m| m.is_ok()))
                    });
                    let same_raster = previous.as_ref().is_some_and(|w| {
                        w.raster_light == self.light
                            && w.raster_font.to_bits() == self.font_size.to_bits()
                            && w.raster_dpi.to_bits() == self.graphic_dpi.to_bits()
                    });
                    let (view, observer, mut width, mut height, mut raster) =
                        if let Some(previous) = previous {
                            (
                                previous.view.clone(),
                                previous._observer.clone(),
                                previous.width,
                                previous.height,
                                (reuse_geometry && same_raster)
                                    .then_some(previous.graphic)
                                    .flatten(),
                            )
                        } else {
                            let view = cx.new(|cx| TextViewState::markdown(&document.markdown, cx));
                            let observer = Rc::new(cx.observe(&view, |pane, _, cx| {
                                pane.last_presentation = None;
                                cx.notify();
                            }));
                            (
                                view,
                                observer,
                                self.font_size * 4.,
                                self.font_size * 1.5,
                                None,
                            )
                        };
                    if let Some((kind, source)) = graphic.as_ref()
                        && raster.is_none()
                    {
                        raster = service.cached(
                            *kind,
                            source,
                            self.light,
                            self.font_size,
                            self.graphic_dpi,
                        );
                    }
                    if !reuse_geometry
                        && let Some(Ok(asset)) = measured.as_ref().map(|m| m.as_ref().as_ref())
                    {
                        let kind = graphic
                            .as_ref()
                            .map(|(kind, _)| *kind)
                            .unwrap_or(inkstone_core::graphics::Kind::InlineMath);
                        let scale = crate::native_graphics::scaled(kind, self.font_size);
                        width = asset.width * scale;
                        height = (asset.height * scale).max(self.font_size * 1.5);
                    }
                    Widget {
                        source: candidate.source,
                        block: candidate.block,
                        role: candidate.role,
                        numbers,
                        targets,
                        formula: graphic
                            .filter(|_| measured.as_ref().is_some_and(|measured| measured.is_ok())),
                        graphic_source: measured
                            .as_ref()
                            .filter(|measured| measured.is_ok())
                            .map(|_| self.parse_source.clone()),
                        measured,
                        graphic: raster,
                        raster_light: self.light,
                        raster_font: self.font_size,
                        raster_dpi: self.graphic_dpi,
                        width,
                        height,
                        view,
                        document: Arc::new(document),
                        _observer: observer,
                    }
                },
            )
            .collect();
    }

    // Keep unchanged objects visible while the full reading document
    // is rebuilt. Revalidate syntax as well as bytes: edits outside a formula
    // can turn it into code or otherwise change its Markdown context.
    pub(super) fn retain_live_objects(&mut self, snapshot: &Arc<inkstone_core::syntax::Snapshot>) {
        let old = self.parse_source.as_ref();
        let new = snapshot.source.as_ref();
        let prefix = old
            .bytes()
            .zip(new.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let suffix = old.as_bytes()[prefix..]
            .iter()
            .rev()
            .zip(new.as_bytes()[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let candidates = inkstone_core::preview::candidates(snapshot);
        let current_source = SharedString::from(new.to_owned());
        for widget in &mut self.live_objects {
            let current_graphic = widget
                .graphic_source
                .as_ref()
                .is_some_and(|s| s.as_ref() == old);
            let local_document = widget.formula.is_none()
                && widget.role == Role::Content
                && widget.numbers.is_empty()
                && widget.targets.is_empty()
                && widget.document.source_matches(&self.current_path, old);
            if !current_graphic && !local_document {
                continue;
            }
            let range = if widget.source.end <= prefix {
                Some(widget.source.clone())
            } else if widget.source.start >= old.len() - suffix {
                Some(
                    new.len() - (old.len() - widget.source.start)
                        ..new.len() - (old.len() - widget.source.end),
                )
            } else {
                None
            };
            if let Some(range) = range.filter(|range| {
                candidates
                    .iter()
                    .any(|c| c.source == *range && c.block == widget.block && c.role == widget.role)
            }) {
                if current_graphic {
                    widget.source = range;
                    widget.graphic_source = Some(current_source.clone());
                } else if let Some(document) = widget
                    .document
                    .rebase_local_fragment(
                        &self.current_path,
                        old,
                        snapshot.source.clone(),
                        widget.source.clone(),
                        range.clone(),
                    )
                    .or_else(|| {
                        // Callouts, task lists, embeds and tables with links also
                        // carry dependencies (or brackets in their source). Resolve
                        // the fragment again before retaining its measured view;
                        // byte equality alone cannot validate reference definitions.
                        let mut document = inkstone_core::preview::content_document(
                            &self.reference_index,
                            &self.current_path,
                            snapshot.clone(),
                            range.clone(),
                        );
                        if self.heading_numbering {
                            document.number_headings();
                        }
                        (document.markdown == widget.document.markdown
                            && document.references.len() == widget.document.references.len()
                            && document
                                .references
                                .iter()
                                .zip(&widget.document.references)
                                .all(|(a, b)| {
                                    a.from == b.from && a.target == b.target && a.wiki == b.wiki
                                }))
                        .then_some(document)
                    })
                {
                    widget.source = range;
                    widget.document = Arc::new(document);
                }
            } else {
                widget.graphic_source = None;
            }
        }
        // Footnote roles depend on document-wide numbering and on the final
        // content block. Rebuild that metadata before the intermediate frame,
        // then retain only projections whose visible content is unchanged.
        if self.live_objects.iter().any(|w| {
            (w.role != Role::Content || !w.numbers.is_empty())
                && !w.document.source_matches(&self.current_path, new)
        }) {
            let reading = inkstone_core::rendering::reading_snapshot(
                &self.reference_index,
                &self.current_path,
                snapshot.clone(),
                0..new.len(),
            );
            let fragments = inkstone_core::preview::fragments(
                &self.reference_index,
                &self.current_path,
                snapshot.clone(),
                &reading,
            );
            for widget in &mut self.live_objects {
                if widget.formula.is_some()
                    || widget.document.source_matches(&self.current_path, new)
                {
                    continue;
                }
                let range = if widget.source.end <= prefix {
                    widget.source.clone()
                } else if widget.source.start >= old.len() - suffix {
                    new.len() - (old.len() - widget.source.start)
                        ..new.len() - (old.len() - widget.source.end)
                } else {
                    continue;
                };
                if let Some(fragment) = fragments.iter().find(|f| {
                    f.candidate.source == range
                        && f.candidate.block == widget.block
                        && f.candidate.role == widget.role
                        && f.document.markdown == widget.document.markdown
                        && f.numbers == widget.numbers
                        && f.document.references.len() == widget.document.references.len()
                        && f.document
                            .references
                            .iter()
                            .zip(&widget.document.references)
                            .all(|(a, b)| {
                                a.from == b.from && a.target == b.target && a.wiki == b.wiki
                            })
                }) {
                    widget.source = range;
                    widget.document = Arc::new(fragment.document.clone());
                    widget.targets = fragment.targets.clone();
                }
            }
        }
    }

    pub(super) fn active_live_objects(
        &self,
        source: &str,
        selections: &[Range<usize>],
        matches: &[Range<usize>],
    ) -> Vec<gpui_base::input::DisplayObject> {
        if !self.live || self.reading {
            return vec![];
        }
        self.live_objects
            .iter()
            .filter(|w| {
                w.role != Role::Hidden
                    && (if w.formula.is_some() {
                        w.graphic_source
                            .as_ref()
                            .is_some_and(|s| s.as_ref() == source)
                    } else {
                        w.document.source_matches(&self.current_path, source)
                    })
                    && !selections.iter().chain(matches).any(|s| {
                        if s.is_empty() {
                            w.source.start <= s.start && s.start <= w.source.end
                        } else {
                            s.start < w.source.end && w.source.start < s.end
                        }
                    })
            })
            .map(|w| gpui_base::input::DisplayObject {
                id: w.source.start as u64,
                source: w.source.clone(),
                size: size(px(w.width.max(1.)), px(w.height.max(1.))),
                baseline: None,
            })
            .collect()
    }

    pub(super) fn hidden_live_ranges(
        &self,
        source: &str,
        selections: &[Range<usize>],
        matches: &[Range<usize>],
    ) -> Vec<Range<usize>> {
        if !self.live || self.reading {
            return vec![];
        }
        self.live_objects
            .iter()
            .filter(|w| {
                w.role == Role::Hidden
                    && w.document.source_matches(&self.current_path, source)
                    && !selections.iter().chain(matches).any(|s| {
                        if s.is_empty() {
                            w.source.start <= s.start && s.start <= w.source.end
                        } else {
                            s.start < w.source.end && w.source.start < s.end
                        }
                    })
            })
            .map(|w| w.source.clone())
            .collect()
    }

    pub(crate) fn enqueue_graphic(
        &mut self,
        kind: inkstone_core::graphics::Kind,
        source: String,
        light: bool,
        font: f32,
        dpi: f32,
        cx: &mut Context<Self>,
    ) {
        // Keep ownership of running tasks so dropping the pane cancels them,
        // but do not retain every completed raster job for the pane's lifetime.
        self.graphic_tasks.retain(|task| !task.is_ready());
        let service = crate::native_graphics::Service::get(cx);
        if service.cached(kind, &source, light, font, dpi).is_some() {
            self.attach_raster(kind, &source, cx);
            return;
        }
        let Some(permit) = service.begin(kind, &source, light, font, dpi) else {
            return;
        };
        self.graphic_tasks.push(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .spawn({
                    let source = source.clone();
                    async move {
                        let _ = service.prepare(kind, &source, light, font, dpi);
                    }
                })
                .await;
            drop(permit);
            let _ = this.update(cx, |this, cx| {
                this.attach_raster(kind, &source, cx);
                // A full batch may have left more visible formulas waiting.
                this.refresh_visible_graphics(cx);
            });
        }));
    }

    pub(super) fn refresh_visible_graphics(&mut self, cx: &mut Context<Self>) {
        if self.reading || !self.live || self.editor.read(cx).is_composing() {
            return;
        }
        let pending = {
            let editor = self.editor.read(cx);
            let viewport = editor.input_bounds();
            let slack = viewport.size.height.max(px(self.font_size * 8.));
            let laid_out = self.live_objects.iter().any(|widget| {
                editor
                    .display_object_bounds(widget.source.start as u64)
                    .is_some()
            });
            let mut ordinal = 0usize;
            self.live_objects
                .iter()
                .filter_map(|widget| {
                    let formula = widget.formula.clone()?;
                    if widget.graphic.is_some() {
                        return None;
                    }
                    let near = if laid_out {
                        editor
                            .display_object_bounds(widget.source.start as u64)
                            .is_some_and(|bounds| {
                                bounds.bottom() > viewport.top() - slack
                                    && bounds.top() < viewport.bottom() + slack
                            })
                    } else {
                        let index = ordinal;
                        ordinal += 1;
                        index < 12
                    };
                    near.then_some(formula)
                })
                .collect::<Vec<_>>()
        };
        let (light, font, dpi) = (self.light, self.font_size, self.graphic_dpi);
        for (kind, source) in pending {
            self.enqueue_graphic(kind, source, light, font, dpi, cx);
        }
    }

    fn attach_raster(
        &mut self,
        kind: inkstone_core::graphics::Kind,
        source: &str,
        cx: &mut Context<Self>,
    ) {
        let service = crate::native_graphics::Service::get(cx);
        let Some(prepared) =
            service.cached(kind, source, self.light, self.font_size, self.graphic_dpi)
        else {
            return;
        };
        let current = self.parse_source.clone();
        for widget in &mut self.live_objects {
            if widget
                .formula
                .as_ref()
                .is_some_and(|(widget_kind, text)| *widget_kind == kind && text == source)
                && widget
                    .graphic_source
                    .as_ref()
                    .is_some_and(|s| s.as_ref() == current.as_ref())
            {
                widget.graphic = Some(prepared.clone());
                widget.raster_light = self.light;
                widget.raster_font = self.font_size;
                widget.raster_dpi = self.graphic_dpi;
            }
        }
        if self.reading {
            self.preview
                .update(cx, |state, cx| state.invalidate_inline_layout(cx));
        }
        // Tables and callouts paint formulas through the reading plugin, so a
        // finished raster has to invalidate those views as well as the overlay.
        let nested: Vec<_> = self
            .live_objects
            .iter()
            .filter(|widget| widget.formula.is_none())
            .map(|widget| widget.view.clone())
            .collect();
        for view in nested {
            view.update(cx, |state, cx| state.invalidate_inline_layout(cx));
        }
        cx.notify();
    }
}

struct Appearance {
    root: PathBuf,
    files: Arc<index::Index>,
    font: f32,
    line_spacing: f32,
    light: bool,
    strict: bool,
    font_family: SharedString,
}

// Text rows center their ascent/descent within the reserved line height.
// Reserve both sides of that baseline so fractions and deep subscripts fit.
fn inline_math_height(height: f32, baseline: f32, base_height: f32, bias: f32) -> f32 {
    base_height
        .max(2. * (baseline - bias))
        .max(2. * (height - baseline + bias))
}

fn element(
    widget: &Widget,
    pane: WeakEntity<EditorPane>,
    appearance: &Appearance,
    row_height: Pixels,
    available: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let document = widget.document.clone();
    let image_document = document.clone();
    let task_document = document.clone();
    let task_pane = pane.clone();
    let link_pane = pane.clone();
    let source_pane = pane.clone();
    let start = widget.source.start;
    let footnote = widget.role == Role::Reference;
    let targets = widget.targets.clone();
    let target_view = widget.view.clone();
    let root = appearance.root.clone();
    let files = appearance.files.clone();
    let font = appearance.font;
    let light = appearance.light;
    let sprite = widget
        .graphic
        .as_ref()
        .and_then(|g| g.as_ref().as_ref().ok());
    let sprite_element = sprite.map(|g| {
        if g.kind == inkstone_core::graphics::Kind::Mermaid {
            let scale = (f32::from(available) / g.width).min(1.);
            return crate::native_graphics::diagram_image(g, pane.clone(), start)
                .w(px(g.width * scale))
                .h(px(g.height * scale))
                .into_any_element();
        }
        let image = img(g.image.clone()).w(px(g.width)).h(px(g.height)).when(
            g.kind == inkstone_core::graphics::Kind::BlockMath,
            |image| image.flex_shrink_0().mx_auto(),
        );
        if !widget.block
            && let Some(baseline) = g.baseline
        {
            // Match ShapedLine::paint: its descent is positive, unlike the
            // signed FontMetrics used by TextSystem::baseline_offset.
            let line = window.text_system().shape_line(
                " ".into(),
                px(appearance.font),
                &[TextRun {
                    len: 1,
                    font: Font {
                        family: appearance.font_family.clone(),
                        ..Default::default()
                    },
                    color: window.text_style().color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
                None,
            );
            let base_height = px(appearance.font * 1.5);
            let bias = (line.ascent - line.descent) / 2.;
            let height =
                inline_math_height(g.height, baseline, f32::from(base_height), f32::from(bias));
            let top = row_height.max(px(height)) / 2. + bias - px(baseline);
            div()
                .relative()
                .w(px(g.width))
                .h(px(height))
                .child(
                    image
                        .id(("live-math-image", start))
                        .debug_selector(move || format!("live-math-image-{start}"))
                        .absolute()
                        .top(top),
                )
                .into_any_element()
        } else {
            image.into_any_element()
        }
    });
    div()
        .id(("live-object", start))
        .debug_selector(move || format!("live-object-{start}"))
        .cursor_text()
        .when(sprite.is_some() && widget.block, |view| {
            view.w_full().overflow_x_scroll()
        })
        .when(
            sprite.is_some_and(|g| g.kind == inkstone_core::graphics::Kind::BlockMath),
            |view| view.flex(),
        )
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            window.prevent_default();
            let _ = source_pane.update(cx, |pane, cx| {
                let target = targets.iter().find(|(offset, _, _)| {
                    target_view
                        .read(cx)
                        .bounds_for_source_offset(*offset)
                        .is_some_and(|bounds| bounds.contains(&event.position()))
                });
                if let Some((_, path, _)) = target
                    && path != &pane.current_path
                {
                    cx.emit(EditorEvent::FollowReference(
                        inkstone_core::rendering::Reference {
                            from: pane.current_path.clone(),
                            target: path.to_string_lossy().into_owned(),
                            wiki: true,
                        },
                    ));
                    return;
                }
                let offset = target.map_or(start, |(_, _, offset)| *offset);
                pane.editor.update(cx, |state, cx| {
                    state.set_selected_range(offset..offset, cx);
                    state.focus(window, cx);
                });
                pane.last_presentation = None;
                if footnote || target.is_some() {
                    pane.open_footnote(window, cx);
                }
                cx.notify();
            });
        })
        .when_some(sprite_element, |view, image| view.child(image))
        .when(sprite.is_none(), |view| {
            view.child(
                TextView::new(&widget.view)
                    .code_block_actions(code_blocks::actions)
                    .font_family(appearance.font_family.clone())
                    .markdown_extensions({
                        let mut extensions = crate::native_graphics::extensions(
                            font,
                            window.scale_factor(),
                            light,
                            appearance.strict,
                            pane.clone(),
                            cx,
                        )
                        .footnote_numbers(widget.numbers.clone());
                        if let Role::Footer(ranges) = &widget.role {
                            let ranges = ranges.clone();
                            extensions = extensions
                                .block_parser_first(move |node, _| {
                                    let p = node.position()?;
                                    ranges
                                        .iter()
                                        .any(|r| r.start == p.start.offset && r.end == p.end.offset)
                                        .then(|| {
                                            gpui_base::text::MarkdownNode::new(
                                                "inkstone-hidden-block",
                                                (),
                                            )
                                            .text("")
                                        })
                                })
                                .block_renderer("inkstone-hidden-block", |_, _, _| {
                                    div().h(px(0.)).w(px(0.))
                                });
                        }
                        extensions
                    })
                    .text_size(px(font))
                    .line_height(relative(appearance.line_spacing))
                    .selectable(false)
                    .scrollable(false)
                    .style(
                        // Source lines already supply the space around each live object.
                        markdown_style::text_view(font, appearance.line_spacing, light, cx)
                            .with_paragraph_gap(rems(0.)),
                    )
                    .on_task_toggle(move |offset, checked, window, cx| {
                        cx.stop_propagation();
                        if let Some(target) = task_document
                            .tasks
                            .iter()
                            .find(|t| t.rendered_start == offset)
                            .cloned()
                        {
                            let _ = task_pane.update(cx, |pane, cx| {
                                pane.toggle_task(target, checked, window, cx)
                            });
                        }
                    })
                    .on_link_click(move |url, event, _, cx| {
                        if event.is_right_click() {
                            return;
                        }
                        if let Some(target) = url.strip_prefix("inkstone-image:") {
                            cx.stop_propagation();
                            let _ = link_pane.update(cx, |_, cx| {
                                let reference = target
                                    .strip_prefix("inkstone-reference:")
                                    .and_then(|id| id.parse::<usize>().ok())
                                    .and_then(|id| document.references.get(id))
                                    .cloned();
                                if let Some(reference) = reference {
                                    cx.emit(EditorEvent::PreviewImage(reference));
                                }
                            });
                            return;
                        }
                        cx.stop_propagation();
                        let new_tab = event.modifiers().secondary();
                        let _ = link_pane.update(cx, |_, cx| {
                            if let Some(reference) = url
                                .strip_prefix("inkstone-reference:")
                                .and_then(|id| id.parse::<usize>().ok())
                                .and_then(|id| document.references.get(id))
                                .cloned()
                            {
                                if !reference.wiki
                                    && inkstone_core::rendering::is_external_link(&reference.target)
                                {
                                    cx.open_url(&reference.target);
                                } else {
                                    cx.emit(if new_tab {
                                        EditorEvent::FollowReferenceInNewTab(reference)
                                    } else {
                                        EditorEvent::FollowReference(reference)
                                    });
                                }
                            } else if inkstone_core::rendering::is_external_link(url) {
                                cx.open_url(url);
                            }
                        });
                    })
                    .image_link(|uri| Some(format!("inkstone-image:{uri}").into()))
                    .image_source(move |uri| {
                        if let Some(reference) = uri
                            .to_string()
                            .strip_prefix("inkstone-reference:")
                            .and_then(|id| id.parse::<usize>().ok())
                            .and_then(|id| image_document.references.get(id))
                        {
                            if !reference.wiki
                                && inkstone_core::rendering::is_remote_image(&reference.target)
                            {
                                return gpui_base::text::uri_image_source(
                                    reference.target.clone().into(),
                                );
                            }
                            return inkstone_core::rendering::asset_path(
                                &root,
                                reference,
                                &files.files,
                            )
                            .unwrap_or_else(|| root.join(".inkstone-missing-image"))
                            .into();
                        }
                        uri.clone().into()
                    }),
            )
        })
        .into_any_element()
}

pub(super) fn overlay(view: &EditorPane, pane: WeakEntity<EditorPane>) -> impl IntoElement + use<> {
    let editor = view.editor.clone();
    let appearance = Appearance {
        root: view.vault_root.clone(),
        files: view.reference_index.clone(),
        font: view.font_size,
        line_spacing: view.line_spacing,
        light: view.light,
        strict: view.strict_line_breaks,
        font_family: view.text_font.clone(),
    };
    live_overlay(editor, move |editor, viewport, window, cx| {
        let content = editor.read(cx).text_bounds().unwrap_or(viewport);
        // Input prepaint has published this frame's geometry. Clone only
        // intersecting widgets here, rather than every document object in render.
        let widgets: Vec<_> = pane
            .upgrade()
            .map(|pane| {
                pane.read(cx)
                    .live_objects
                    .iter()
                    .filter_map(|widget| {
                        let bounds = editor
                            .read(cx)
                            .display_object_bounds(widget.source.start as u64)?;
                        viewport
                            .intersects(&bounds)
                            .then(|| (widget.clone(), bounds))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut elements = vec![];
        for (widget, bounds) in &widgets {
            let available = (content.right() - bounds.left()).max(px(1.));
            let available = if widget.block {
                editor
                    .read(cx)
                    .block_wrap_width_at(widget.source.start)
                    .unwrap_or(available)
            } else {
                available
            };
            let row_height = editor
                .read(cx)
                .range_to_bounds(&(widget.source.start..widget.source.start))
                .map_or(bounds.size.height, |row| row.size.height);
            let mut view = element(
                widget,
                pane.clone(),
                &appearance,
                row_height,
                available,
                window,
                cx,
            );
            let width = if widget.block {
                AvailableSpace::Definite(available)
            } else {
                AvailableSpace::MaxContent
            };
            let mut measured =
                view.layout_as_root(size(width, AvailableSpace::MinContent), window, cx);
            // Inline images keep their natural size when it fits. Give
            // oversized content a definite width so percentage image
            // limits resolve before measuring the reserved height.
            if !widget.block && measured.width > available {
                view = element(
                    widget,
                    pane.clone(),
                    &appearance,
                    row_height,
                    available,
                    window,
                    cx,
                );
                measured = view.layout_as_root(
                    size(
                        AvailableSpace::Definite(available),
                        AvailableSpace::MinContent,
                    ),
                    window,
                    cx,
                );
            }
            let next_width = f32::from(if widget.block {
                available
            } else {
                measured.width.min(available)
            })
            .clamp(1., 8192.);
            let next_height = f32::from(measured.height).clamp(appearance.font * 1.5, 8192.);
            if (next_width - widget.width).abs() > 0.5 || (next_height - widget.height).abs() > 0.5
            {
                let weak = pane.clone();
                let range = widget.source.clone();
                let text = widget.document.markdown.clone();
                window.defer(cx, move |_, cx| {
                    let _ = weak.update(cx, |pane, cx| {
                        if pane.editor.read(cx).is_composing() {
                            return;
                        }
                        if let Some(current) = pane
                            .live_objects
                            .iter_mut()
                            .find(|w| w.source == range && w.document.markdown == text)
                        {
                            if pane.pending_live_anchor.is_none()
                                && pane.editor.read(cx).scroll_offset().y < px(0.)
                            {
                                pane.pending_live_anchor =
                                    pane.editor.read(cx).display_scroll_anchor();
                            }
                            current.width = next_width;
                            current.height = next_height;
                            pane.last_presentation = None;
                            cx.notify();
                        }
                    });
                });
            }
            // Already measured above: reusing that layout avoids a
            // second rich-document layout on every scroll frame.
            view.prepaint_at(bounds.origin, window, cx);
            elements.push(view);
        }
        elements
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[gpui::test]
    fn indented_code_block_follows_its_list_item(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let source = format!(
            "- 方案\n  1. 示例\n\n     ```ts\n{}     ```\n\n后文",
            "     const n = 1;\n".repeat(16)
        );
        let handle = cx.add_window(|w, cx| EditorPane::new(&source, w, cx));
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        for width in [800., 460., 720.] {
            visual.simulate_resize(size(px(width), px(1000.)));
            for _ in 0..8 {
                visual.run_until_parked();
                visual.update(|w, cx| w.draw(cx).clear(cx));
            }
            handle
                .update(&mut visual, |pane, _, cx| {
                    let editor = pane.editor.read(cx);
                    let offset = source.find("示例").unwrap();
                    let item = editor.range_to_bounds(&(offset..offset)).unwrap();
                    let block = editor
                        .display_object_bounds(source.find("```").unwrap() as u64)
                        .unwrap();
                    let after = source.find("后文").unwrap();
                    let next = editor.range_to_bounds(&(after..after)).unwrap();
                    assert!(next.top() >= block.bottom());
                    assert!(
                        block.top() >= item.bottom()
                            && block.top() - item.bottom() <= item.size.height * 2.,
                        "item={item:?}, block={block:?}"
                    );
                })
                .unwrap();
        }
    }

    #[gpui::test]
    fn code_copy_button_preserves_source_and_live_projection(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let source = "前文\n\n```rust\nlet 中文 = \"😀\";\n```\n\n后文";
        for reading in [false, true] {
            let handle = cx.add_window(|w, cx| EditorPane::new(source, w, cx));
            handle
                .update(cx, |pane, _, cx| {
                    pane.reading = reading;
                    pane.update_presentation(cx);
                })
                .unwrap();
            let mut visual = VisualTestContext::from_window(handle.into(), cx);
            visual.simulate_resize(size(px(640.), px(480.)));
            for _ in 0..8 {
                visual.run_until_parked();
                visual.update(|w, cx| w.draw(cx).clear(cx));
            }
            let bounds = visual
                .debug_bounds("copy-code-control")
                .expect("code copy button");
            visual.simulate_click(bounds.center(), Modifiers::default());
            visual.update(|_, cx| {
                assert_eq!(
                    cx.read_from_clipboard().unwrap().text().unwrap(),
                    "let 中文 = \"😀\";"
                )
            });
            handle
                .update(&mut visual, |pane, _, cx| {
                    assert_eq!(pane.editor.read(cx).value().as_ref(), source);
                    assert_eq!(pane.editor.read(cx).selected_range(), 0..0);
                    if !reading {
                        assert_eq!(pane.editor.read(cx).display_objects().len(), 1);
                    }
                })
                .unwrap();
        }
    }

    #[gpui::test]
    fn code_blocks_preview_reveal_and_edit_without_changing_source(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let source = "前文\n\n> ```rust\n> let 中文 = \"😀\";\n> ```\n\n后文";
        let handle = cx.add_window(|w, cx| EditorPane::new(source, w, cx));
        cx.run_until_parked();
        handle
            .update(cx, |pane, window, cx| {
                assert_eq!(pane.live_objects.len(), 1);
                let widget = &pane.live_objects[0];
                assert_eq!(
                    widget.view.read(cx).rendered_text().as_str().trim(),
                    "let 中文 = \"😀\";"
                );
                let range = widget.source.clone();
                assert_eq!(
                    pane.active_live_objects(source, std::slice::from_ref(&(0..0)), &[])
                        .len(),
                    1
                );
                let cursor = source.find("中文").unwrap();
                assert!(
                    pane.active_live_objects(source, std::slice::from_ref(&(cursor..cursor)), &[])
                        .is_empty()
                );
                assert!(
                    pane.active_live_objects(
                        source,
                        std::slice::from_ref(&(0..0)),
                        std::slice::from_ref(&(cursor..cursor + 6))
                    )
                    .is_empty()
                );
                assert!(
                    pane.active_live_objects(source, std::slice::from_ref(&(0..source.len())), &[])
                        .is_empty()
                );
                pane.reading = true;
                assert!(
                    pane.active_live_objects(source, std::slice::from_ref(&(0..0)), &[])
                        .is_empty()
                );
                pane.reading = false;
                pane.live = false;
                assert!(
                    pane.active_live_objects(source, std::slice::from_ref(&(0..0)), &[])
                        .is_empty()
                );
                pane.live = true;
                pane.editor.update(cx, |state, cx| {
                    state.set_selected_range(cursor..cursor + 6, cx);
                    state.replace("变量", window, cx);
                });
                pane.update_presentation(cx);
                assert_eq!(
                    pane.editor.read(cx).value().as_ref(),
                    source.replace("中文", "变量")
                );
                pane.editor.update(cx, |state, cx| {
                    state.undo(&gpui_component::input::Undo, window, cx)
                });
                pane.update_presentation(cx);
                assert_eq!(pane.editor.read(cx).value().as_ref(), source);
                assert_eq!(&source[range], "```rust\n> let 中文 = \"😀\";\n> ```");
            })
            .unwrap();
    }

    #[gpui::test]
    fn clicking_note_images_requests_preview_without_editing_source(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let root =
            std::env::temp_dir().join(format!("inkstone-image-click-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        std::fs::write(root.join("preview.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="80"><rect width="160" height="80" fill="red"/></svg>"#).unwrap();
        for reading in [false, true] {
            for image in ["![[preview.svg]]", "![preview](preview.svg)"] {
                let source = format!("before\n\n{image}\n\nafter");
                let handle = cx.add_window(|w, cx| EditorPane::new(&source, w, cx));
                let received = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
                let events = received.clone();
                handle
                    .update(cx, |pane, _, cx| {
                        pane.vault_root = root.clone();
                        pane.set_paths(Arc::new(vec!["preview.svg".into()]));
                        pane.reading = reading;
                        cx.subscribe(&cx.entity(), move |_, _, event: &EditorEvent, _| {
                            if let EditorEvent::PreviewImage(reference) = event {
                                events.lock().unwrap().push(reference.target.clone());
                            }
                        })
                        .detach();
                        cx.notify();
                    })
                    .unwrap();
                let mut visual = VisualTestContext::from_window(handle.into(), cx);
                for _ in 0..12 {
                    visual.run_until_parked();
                    visual.update(|w, cx| w.draw(cx).clear(cx));
                }
                let position = handle
                    .update(&mut visual, |pane, _, cx| {
                        let bounds = if reading {
                            let offset = pane.rendered.markdown.find("![").unwrap();
                            pane.preview
                                .read(cx)
                                .bounds_for_source_offset(offset)
                                .unwrap()
                        } else {
                            pane.live_objects[0].view.read(cx).bounds()
                        };
                        point(bounds.left() + px(40.), bounds.top() + px(40.))
                    })
                    .unwrap();
                visual.simulate_click(position, Modifiers::default());
                assert_eq!(
                    *received.lock().unwrap(),
                    vec!["preview.svg"],
                    "reading={reading}, {image}"
                );
                handle
                    .update(&mut visual, |pane, _, cx| {
                        assert_eq!(pane.editor.read(cx).value().as_ref(), source)
                    })
                    .unwrap();
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui::test]
    fn large_images_fit_live_editor_and_preserve_aspect_ratio(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let root = std::env::temp_dir().join(format!("inkstone-live-image-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        std::fs::write(root.join("large.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg" width="2400" height="1200"><rect width="2400" height="1200" fill="red"/></svg>"#).unwrap();
        let source = "before\n\n![[large.svg]]\n\nafter";
        let handle = cx.add_window(|w, cx| EditorPane::new(source, w, cx));
        handle
            .update(cx, |pane, _, cx| {
                pane.vault_root = root.clone();
                pane.set_paths(Arc::new(vec!["large.svg".into()]));
                cx.notify();
            })
            .unwrap();
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        for _ in 0..12 {
            visual.run_until_parked();
            visual.update(|w, cx| w.draw(cx).clear(cx));
        }
        handle
            .update(&mut visual, |pane, _, cx| {
                let widget = &pane.live_objects[0];
                let state = pane.editor.read(cx);
                let bounds = widget.view.read(cx).bounds();
                let viewport = state.input_bounds();
                assert!(
                    bounds.size.width > px(100.),
                    "image did not load: {bounds:?}"
                );
                assert!(
                    bounds.right() <= viewport.right(),
                    "image extends beyond editor: {bounds:?} {viewport:?}"
                );
                assert!(
                    ((bounds.size.width / bounds.size.height) - 2.).abs() < 0.05,
                    "image aspect ratio changed: {bounds:?}"
                );
                assert!((widget.height - f32::from(bounds.size.height)).abs() < 1.);
                assert_eq!(state.value().as_ref(), source);
            })
            .unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[gpui::test]
    fn unchanged_images_stay_visible_during_edits_before_background_parse(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for image in [
            "![alt](image.png)",
            "![[image.png]]",
            "![alt][pic]",
            "![pic][]",
            "![pic]",
        ] {
            let source = format!("top\n\n{image}\n\ntail\n\n[pic]: image.png");
            let handle = cx.add_window(|w, cx| EditorPane::new(&source, w, cx));
            cx.run_until_parked();
            handle
                .update(cx, |pane, window, cx| {
                    let original = pane.live_objects[0].clone();
                    // No executor yield: assert the intermediate frame, not only
                    // the eventual background result that previously hid the flash.
                    for (at_start, text) in [(true, "中文😀\n"), (true, "more "), (false, "\nend")]
                    {
                        pane.editor.update(cx, |state, cx| {
                            let at = if at_start { 0 } else { state.value().len() };
                            state.set_selected_range(at..at, cx);
                            state.replace_text_in_range(None, text, window, cx);
                        });
                        pane.update_presentation(cx);
                        let current = pane.editor.read(cx).value();
                        let objects = pane.editor.read(cx).display_objects();
                        assert_eq!(objects.len(), 1, "{image} disappeared during editing");
                        let start = current.find(image).unwrap();
                        assert_eq!(objects[0].source, start..start + image.len());
                        assert_eq!(
                            objects[0].size,
                            size(px(original.width), px(original.height))
                        );
                        assert_eq!(pane.live_objects[0].view, original.view);
                        assert!(
                            pane.live_objects[0]
                                .document
                                .source_matches(&pane.current_path, &current)
                        );
                        assert_eq!(
                            pane.live_objects[0].document.references[0].target,
                            "image.png"
                        );
                    }
                    // Entering the image source still reveals it for editing.
                    let at = pane.live_objects[0].source.start + 2;
                    pane.editor
                        .update(cx, |state, cx| state.set_selected_range(at..at, cx));
                    pane.update_presentation(cx);
                    assert!(pane.editor.read(cx).display_objects().is_empty());
                })
                .unwrap();
        }
    }

    #[gpui::test]
    fn dependent_content_stays_visible_before_background_parse(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for content in [
            "> [!note]+ title\n> body",
            "> [!note]+ tasks\n> - [ ] 中文😀",
            "| A | B |\n| --- | --- |\n| [link][ref] | text |",
            "| A | B |\n| --- | --- |\n| [unresolved] | text |",
            "```rust\nlet a = [1, 2];\n```",
        ] {
            let source = format!("top\n\n{content}\n\ntail\n\n[ref]: other.md");
            let handle = cx.add_window(|w, cx| EditorPane::new(&source, w, cx));
            let mut visual = VisualTestContext::from_window(handle.into(), cx);
            for _ in 0..10 {
                visual.run_until_parked();
                visual.update(|w, cx| w.draw(cx).clear(cx));
            }
            handle
                .update(&mut visual, |pane, window, cx| {
                    let original = pane.live_objects[0].clone();
                    for inserted in ["中文😀\n", "more "] {
                        pane.editor.update(cx, |state, cx| {
                            state.set_selected_range(0..0, cx);
                            state.replace_text_in_range(None, inserted, window, cx);
                        });
                        pane.update_presentation(cx);
                        let current = pane.editor.read(cx).value();
                        let objects = pane.editor.read(cx).display_objects();
                        assert_eq!(objects.len(), 1, "{content} disappeared before parsing");
                        assert_eq!(
                            objects[0].size,
                            size(px(original.width), px(original.height))
                        );
                        assert_eq!(pane.live_objects[0].view, original.view);
                        assert!(
                            pane.live_objects[0]
                                .document
                                .source_matches(&pane.current_path, &current)
                        );
                        let expected = inkstone_core::rendering::reading_snapshot(
                            &pane.reference_index,
                            &pane.current_path,
                            pane.syntax_snapshot.clone().unwrap(),
                            objects[0].source.clone(),
                        );
                        let actual = &pane.live_objects[0].document.tasks;
                        assert_eq!(actual.len(), expected.tasks.len());
                        for (a, b) in actual.iter().zip(&expected.tasks) {
                            assert_eq!(
                                (&a.path, &a.marker, &a.baseline),
                                (&b.path, &b.marker, &b.baseline)
                            );
                        }
                    }
                })
                .unwrap();
        }
    }

    #[gpui::test]
    fn changed_image_dependencies_and_context_do_not_retain_stale_images(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for (source, before, after) in [
            ("top\n\n![alt][pic]\n\n[pic]: old.png", "old.png", "new.png"),
            ("top\n\n![alt](old.png)", "old.png", "new.png"),
            ("top\n\n![[old.png]]", "old.png", "new.png"),
            ("top\n\n![alt](old.png)", "top", "```"),
        ] {
            let handle = cx.add_window(|w, cx| EditorPane::new(source, w, cx));
            cx.run_until_parked();
            handle
                .update(cx, |pane, window, cx| {
                    assert_eq!(pane.live_objects.len(), 1);
                    let start = source.find(before).unwrap();
                    pane.editor.update(cx, |state, cx| {
                        state.set_selected_range(start..start + before.len(), cx);
                        state.replace_text_in_range(None, after, window, cx);
                        state.set_selected_range(0..0, cx);
                    });
                    pane.update_presentation(cx);
                    assert!(
                        pane.editor.read(cx).display_objects().is_empty(),
                        "{source}"
                    );
                })
                .unwrap();
        }
    }

    #[gpui::test]
    fn ime_keeps_prepared_objects_and_hidden_rows_stable_until_commit_or_cancel(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let source = "plain\r\n\r\n$x^2$\r\n\r\n| A | B |\r\n| --- | --- |\r\n| 中文 | 😀 |\r\n\r\n> [!note]+ title\r\n> body\r\n\r\ntail";
        for commit in [true, false] {
            let handle = cx.add_window(|window, cx| EditorPane::new(source, window, cx));
            let mut visual = VisualTestContext::from_window(handle.into(), cx);
            for _ in 0..10 {
                visual.run_until_parked();
                visual.update(|window, cx| window.draw(cx).clear(cx));
            }
            let (objects, hidden, revision) = handle
                .update(&mut visual, |pane, _, cx| {
                    let state = pane.editor.read(cx);
                    (
                        state.display_objects().to_vec(),
                        state.concealed_lines().to_vec(),
                        pane.parse_revision,
                    )
                })
                .unwrap();
            assert_eq!(objects.len(), 3);
            assert!(!hidden.is_empty());
            for text in ["n", "ni"] {
                handle
                    .update(&mut visual, |pane, window, cx| {
                        pane.editor.update(cx, |state, cx| {
                            if !state.is_composing() {
                                state.set_selected_range(0..0, cx);
                            }
                            state.replace_and_mark_text_in_range(None, text, None, window, cx);
                        });
                    })
                    .unwrap();
                for _ in 0..3 {
                    visual.run_until_parked();
                    visual.update(|window, cx| window.draw(cx).clear(cx));
                }
                handle
                    .update(&mut visual, |pane, _, cx| {
                        let state = pane.editor.read(cx);
                        assert!(state.is_composing());
                        assert_eq!(pane.parse_revision, revision);
                        assert_eq!(state.concealed_lines(), hidden);
                        assert_eq!(state.display_objects().len(), objects.len());
                        for (before, current) in objects.iter().zip(state.display_objects()) {
                            assert_eq!(current.id, before.id);
                            assert_eq!(current.size, before.size);
                            assert_eq!(
                                current.source,
                                before.source.start + text.len()..before.source.end + text.len()
                            );
                            assert!(state.display_object_bounds(current.id).is_some());
                        }
                    })
                    .unwrap();
            }
            handle
                .update(&mut visual, |pane, window, cx| {
                    pane.editor.update(cx, |state, cx| {
                        if commit {
                            state.replace_text_in_range(None, "你", window, cx);
                        } else {
                            state.replace_and_mark_text_in_range(None, "", None, window, cx);
                        }
                    });
                })
                .unwrap();
            for _ in 0..10 {
                visual.run_until_parked();
                visual.update(|window, cx| window.draw(cx).clear(cx));
            }
            handle
                .update(&mut visual, |pane, window, cx| {
                    assert!(!pane.editor.read(cx).is_composing());
                    assert_eq!(pane.editor.read(cx).display_objects().len(), objects.len());
                    assert_eq!(
                        pane.editor.read(cx).value().as_ref(),
                        if commit {
                            format!("你{source}")
                        } else {
                            source.to_string()
                        }
                    );
                    if commit {
                        pane.editor.update(cx, |state, cx| {
                            state.undo(&gpui_base::input::Undo, window, cx)
                        });
                    }
                    assert_eq!(pane.editor.read(cx).value().as_ref(), source);
                })
                .unwrap();
        }
    }
    #[gpui::test]
    fn unchanged_table_keeps_projection_geometry_and_mapping_before_background_parse(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let source = "top\n\n| A | B |\n| --- | --- |\n| 中文 | **bold** |\n\ntail";
        let handle = cx.add_window(|w, cx| EditorPane::new(source, w, cx));
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        for _ in 0..10 {
            visual.run_until_parked();
            visual.update(|w, cx| w.draw(cx).clear(cx));
        }
        handle
            .update(&mut visual, |pane, window, cx| {
                assert_eq!(pane.editor.read(cx).display_objects().len(), 1);
                let original = pane.live_objects[0].clone();
                for inserted in ["中文😀\n", "more "] {
                    pane.editor.update(cx, |state, cx| {
                        state.set_selected_range(0..0, cx);
                        state.replace_text_in_range(None, inserted, window, cx);
                    });
                    pane.update_presentation(cx);
                    let current = pane.editor.read(cx).value();
                    let shift = current.len() - source.len();
                    let objects = pane.editor.read(cx).display_objects();
                    assert_eq!(
                        objects.len(),
                        1,
                        "unchanged table must not disappear while parsing"
                    );
                    assert_eq!(
                        objects[0].source,
                        original.source.start + shift..original.source.end + shift
                    );
                    assert_eq!(
                        objects[0].size,
                        size(px(original.width), px(original.height))
                    );
                    let retained = &pane.live_objects[0];
                    assert_eq!(retained.view, original.view);
                    assert!(
                        retained
                            .document
                            .source_matches(&pane.current_path, &current)
                    );
                    for (offset, _) in source[original.source.clone()].char_indices() {
                        assert_eq!(
                            retained
                                .document
                                .output_offset(&pane.current_path, retained.source.start + offset),
                            original
                                .document
                                .output_offset(&pane.current_path, original.source.start + offset)
                        );
                    }
                }
                let table = pane.live_objects[0].source.clone();
                pane.editor.update(cx, |state, cx| {
                    let at = table.start + 2;
                    state.set_selected_range(at..at, cx);
                    state.replace_text_in_range(None, "changed", window, cx);
                    state.set_selected_range(0..0, cx);
                });
                pane.update_presentation(cx);
                assert!(
                    pane.editor.read(cx).display_objects().is_empty(),
                    "changed table cannot reuse stale content"
                );
            })
            .unwrap();
    }

    #[gpui::test]
    fn table_reference_dependencies_and_syntax_changes_do_not_reuse_stale_projection(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        for (source, inserted) in [
            (
                "top\n\n| A | B |\n| --- | --- |\n| [ref] | text |\n\ntail",
                "[ref]: other.md\n\n",
            ),
            (
                "top\n\n| A | B |\n| --- | --- |\n| plain | text |\n\ntail",
                "```\n",
            ),
        ] {
            let handle = cx.add_window(|w, cx| EditorPane::new(source, w, cx));
            cx.run_until_parked();
            handle
                .update(cx, |pane, window, cx| {
                    assert_eq!(
                        pane.active_live_objects(source, std::slice::from_ref(&(0..0)), &[])
                            .len(),
                        1
                    );
                    pane.editor.update(cx, |state, cx| {
                        state.set_selected_range(0..0, cx);
                        state.replace_text_in_range(None, inserted, window, cx);
                    });
                    pane.update_presentation(cx);
                    assert!(pane.editor.read(cx).display_objects().is_empty());
                })
                .unwrap();
        }
    }

    #[gpui::test]
    fn unchanged_math_stays_rendered_before_background_parse(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let source = "top\n\n行内 $x^2$ 和 $x^2$\n\n$$\n\\frac{1}{2}\n$$\n\ntail";
        let handle = cx.add_window(|w, cx| EditorPane::new(source, w, cx));
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        for _ in 0..10 {
            visual.run_until_parked();
            visual.update(|w, cx| w.draw(cx).clear(cx));
        }
        handle
            .update(&mut visual, |pane, window, cx| {
                assert_eq!(pane.editor.read(cx).display_objects().len(), 3);
                let original = pane.live_objects.clone();
                // Deliberately do not yield to the background executor between edits.
                for (offset, inserted) in [(0, "中文😀"), (0, "more ")] {
                    pane.editor.update(cx, |state, cx| {
                        state.set_selected_range(offset..offset, cx);
                        state.replace_text_in_range(None, inserted, window, cx);
                    });
                    pane.update_presentation(cx);
                    let current = pane.editor.read(cx).value();
                    let shift = current.len() - source.len();
                    let objects = pane.editor.read(cx).display_objects();
                    assert_eq!(objects.len(), 3);
                    for (before, after) in original.iter().zip(objects) {
                        assert_eq!(
                            after.source,
                            before.source.start + shift..before.source.end + shift
                        );
                        assert_eq!(after.size, size(px(before.width), px(before.height)));
                    }
                }
                let end = pane.editor.read(cx).value().len();
                pane.editor.update(cx, |state, cx| {
                    state.set_selected_range(end..end, cx);
                    state.replace_text_in_range(None, " after", window, cx);
                });
                pane.update_presentation(cx);
                assert_eq!(pane.editor.read(cx).display_objects().len(), 3);
                pane.editor.update(cx, |state, cx| {
                    state.set_selected_range(0.."more 中文😀".len(), cx);
                    state.replace_text_in_range(None, "", window, cx);
                });
                pane.update_presentation(cx);
                let objects = pane.editor.read(cx).display_objects();
                assert_eq!(objects.len(), 3);
                for (before, after) in original.iter().zip(objects) {
                    assert_eq!(after.source, before.source);
                }
                let formula = pane.live_objects[0].source.clone();
                pane.editor.update(cx, |state, cx| {
                    state.set_selected_range(formula.start + 1..formula.start + 1, cx);
                });
                pane.update_presentation(cx);
                assert_eq!(pane.editor.read(cx).display_objects().len(), 2);
                pane.editor.update(cx, |state, cx| {
                    state.replace_text_in_range(None, "y", window, cx);
                    state.set_selected_range(0..0, cx);
                });
                pane.update_presentation(cx);
                // The changed formula must not reuse its old graphic.
                assert_eq!(pane.editor.read(cx).display_objects().len(), 2);
                pane.editor.update(cx, |state, cx| {
                    state.replace_text_in_range(None, "```\n", window, cx);
                });
                pane.update_presentation(cx);
                // Unchanged bytes now inside a code fence are no longer formulas.
                assert!(pane.editor.read(cx).display_objects().is_empty());
            })
            .unwrap();
    }

    // GPUI's NoopTextSystem leaves shaped descent signed. Native backends
    // normalize it positive; preserve that distinction in this regression test.
    struct NativeDescentTextSystem;

    impl PlatformTextSystem for NativeDescentTextSystem {
        fn add_fonts(&self, fonts: Vec<std::borrow::Cow<'static, [u8]>>) -> anyhow::Result<()> {
            NoopTextSystem.add_fonts(fonts)
        }
        fn all_font_names(&self) -> Vec<String> {
            NoopTextSystem.all_font_names()
        }
        fn font_id(&self, font: &Font) -> anyhow::Result<FontId> {
            NoopTextSystem.font_id(font)
        }
        fn font_metrics(&self, font: FontId) -> FontMetrics {
            NoopTextSystem.font_metrics(font)
        }
        fn typographic_bounds(&self, font: FontId, glyph: GlyphId) -> anyhow::Result<Bounds<f32>> {
            NoopTextSystem.typographic_bounds(font, glyph)
        }
        fn advance(&self, font: FontId, glyph: GlyphId) -> anyhow::Result<Size<f32>> {
            NoopTextSystem.advance(font, glyph)
        }
        fn glyph_for_char(&self, font: FontId, ch: char) -> Option<GlyphId> {
            NoopTextSystem.glyph_for_char(font, ch)
        }
        fn glyph_raster_bounds(
            &self,
            params: &RenderGlyphParams,
        ) -> anyhow::Result<Bounds<DevicePixels>> {
            NoopTextSystem.glyph_raster_bounds(params)
        }
        fn rasterize_glyph(
            &self,
            params: &RenderGlyphParams,
            bounds: Bounds<DevicePixels>,
        ) -> anyhow::Result<(Size<DevicePixels>, Vec<u8>)> {
            NoopTextSystem.rasterize_glyph(params, bounds)
        }
        fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
            NoopTextSystem.recommended_rendering_mode(font, size)
        }
        fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
            let mut line = NoopTextSystem.layout_line(text, font_size, runs);
            line.descent = line.descent.abs();
            line
        }
    }

    #[gpui::test]
    fn live_math_reserves_baseline_and_retains_measured_geometry_on_reparse(
        cx: &mut TestAppContext,
    ) {
        let mut context = TestAppContext::build_with_text_system(
            cx.dispatcher.clone(),
            None,
            Arc::new(NativeDescentTextSystem),
        );
        let cx = &mut context;
        cx.update(gpui_kit::init);
        let source = "top\n\n文字 $\\frac{1}{2}$ 和 $x_{i_j}$ 重复 $\\frac{1}{2}$ 后续\n\n```mermaid\nflowchart LR\nA --> B\n```\n\ntail";
        for font_size in [14., 16., 24., 32.] {
            let handle = cx.add_window(|w, cx| {
                let mut pane = EditorPane::new(source, w, cx);
                pane.font_size = font_size;
                pane
            });
            let mut visual = VisualTestContext::from_window(handle.into(), cx);
            for _ in 0..10 {
                visual.run_until_parked();
                visual.update(|w, cx| w.draw(cx).clear(cx));
            }
            let image_bounds: Vec<_> = source
                .match_indices('$')
                .step_by(2)
                .map(|(start, _)| {
                    (
                        start,
                        visual
                            .debug_bounds(format!("live-math-image-{start}").leak())
                            .unwrap(),
                    )
                })
                .collect();
            handle
                .update(&mut visual, |pane, window, cx| {
                    let line = window.text_system().shape_line(
                        "文字".into(),
                        px(pane.font_size),
                        &[TextRun {
                            len: "文字".len(),
                            font: Font {
                                family: pane.text_font.clone(),
                                ..Default::default()
                            },
                            color: window.text_style().color,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        }],
                        None,
                    );
                    let bias = (line.ascent - line.descent) / 2.;
                    for widget in pane.live_objects.iter().filter(|w| !w.block) {
                        let graphic = widget.graphic.as_ref().unwrap().as_ref().as_ref().unwrap();
                        let row = pane
                            .editor
                            .read(cx)
                            .range_to_bounds(&(widget.source.start..widget.source.start))
                            .unwrap();
                    let image = image_bounds
                        .iter()
                        .find(|(start, _)| *start == widget.source.start)
                        .unwrap()
                        .1;
                    let text_baseline = row.origin.y
                        + (row.size.height - line.ascent - line.descent) / 2.
                        + line.ascent;
                    let image_baseline = image.origin.y + px(graphic.baseline.unwrap());
                    assert!(
                        f32::from(image_baseline - text_baseline).abs() <= 1.,
                        "{font_size}px formula baseline {image_baseline:?}, text baseline {text_baseline:?}"
                    );
                    let top = row.size.height / 2. + bias - px(graphic.baseline.unwrap());
                    // Layout snaps the reserved height to device pixels.
                    assert!(top >= px(-1.));
                    assert!(top + px(graphic.height) <= row.size.height + px(1.));
                    assert!(widget.height >= graphic.height);
                }
                let old: Vec<_> = pane
                    .live_objects
                    .iter()
                    .map(|w| (w.view.entity_id(), w.width, w.height))
                    .collect();
                let snapshot = Arc::new(inkstone_core::syntax::Snapshot::new(source));
                let reading = inkstone_core::rendering::reading_snapshot(
                    &pane.reference_index,
                    &pane.current_path,
                    snapshot.clone(),
                    0..source.len(),
                );
                let service = crate::native_graphics::Service::get(cx);
                let fragments = inkstone_core::preview::fragments(
                    &pane.reference_index,
                    &pane.current_path,
                    snapshot,
                    &reading,
                )
                .into_iter()
                .map(|fragment| {
                    let measured = fragment
                        .graphic
                        .as_ref()
                        .map(|(kind, text)| service.measure_only(*kind, text, pane.light));
                    (fragment, measured)
                })
                .collect();
                pane.install_live_objects(fragments, cx);
                assert_eq!(
                    old,
                    pane.live_objects
                        .iter()
                        .map(|w| (w.view.entity_id(), w.width, w.height))
                        .collect::<Vec<_>>()
                );
                assert_eq!(pane.editor.read(cx).value().as_ref(), source);
            })
            .unwrap();
        }
    }

    #[gpui::test]
    fn completed_graphic_tasks_do_not_accumulate(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let handle = cx.add_window(|w, cx| EditorPane::new("", w, cx));
        cx.run_until_parked();
        for batch in 0..8 {
            handle
                .update(cx, |pane, _, cx| {
                    for index in 0..4 {
                        pane.enqueue_graphic(
                            inkstone_core::graphics::Kind::InlineMath,
                            format!("x^{{{}}}", batch * 4 + index),
                            pane.light,
                            pane.font_size,
                            pane.graphic_dpi,
                            cx,
                        );
                    }
                    assert!(
                        pane.graphic_tasks.len() <= 4,
                        "completed tasks must be reclaimed before admitting a new batch"
                    );
                })
                .unwrap();
            cx.run_until_parked();
            handle
                .update(cx, |pane, _, cx| {
                    let service = crate::native_graphics::Service::get(cx);
                    for index in 0..4 {
                        let result = service
                            .cached(
                                inkstone_core::graphics::Kind::InlineMath,
                                &format!("x^{{{}}}", batch * 4 + index),
                                pane.light,
                                pane.font_size,
                                pane.graphic_dpi,
                            )
                            .expect("active tasks must finish instead of being cancelled");
                        assert!(result.is_ok());
                    }
                })
                .unwrap();
        }
    }

    #[gpui::test]
    fn theme_changes_replace_live_formula_rasters(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let source = "前文\n\n$x$\n\n$$\ny\n$$\n";
        let handle = cx.add_window(|w, cx| EditorPane::new(source, w, cx));
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.simulate_resize(size(px(640.), px(480.)));
        for light in [false, true, false] {
            handle
                .update(&mut visual, |pane, _, cx| {
                    pane.light = light;
                    cx.notify();
                })
                .unwrap();
            for _ in 0..12 {
                visual.run_until_parked();
                visual.update(|w, cx| w.draw(cx).clear(cx));
            }
            handle
                .update(&mut visual, |pane, _, cx| {
                    let service = crate::native_graphics::Service::get(cx);
                    let formulas: Vec<_> = pane
                        .live_objects
                        .iter()
                        .filter(|widget| widget.formula.is_some())
                        .collect();
                    assert_eq!(formulas.len(), 2);
                    for widget in formulas {
                        let (kind, text) = widget.formula.as_ref().unwrap();
                        let expected =
                            service.prepare(*kind, text, light, pane.font_size, pane.graphic_dpi);
                        assert!(expected.is_ok());
                        assert!(
                            Arc::ptr_eq(
                                widget.graphic.as_ref().expect("finished raster"),
                                &expected
                            ),
                            "live formula must use the current theme raster: {light}"
                        );
                    }
                    assert_eq!(pane.editor.read(cx).value().as_ref(), source);
                })
                .unwrap();
        }
    }

    #[gpui::test]
    fn opening_many_formulas_measures_all_and_rasters_only_the_viewport(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let source = (0..120)
            .map(|i| format!("第{i}行 $x^{{{i}}}$\n\n"))
            .collect::<String>();
        let handle = cx.add_window(|w, cx| EditorPane::new(&source, w, cx));
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.simulate_resize(size(px(640.), px(220.)));
        for _ in 0..16 {
            visual.run_until_parked();
            visual.update(|w, cx| w.draw(cx).clear(cx));
        }
        handle
            .update(&mut visual, |pane, _, cx| {
                let formulas: Vec<_> = pane
                    .live_objects
                    .iter()
                    .filter(|w| w.formula.is_some())
                    .collect();
                assert!(formulas.len() >= 100, "{}", formulas.len());
                assert!(
                    formulas
                        .iter()
                        .all(|w| w.width > 1. && w.measured.is_some())
                );
                let painted = formulas.iter().filter(|w| w.graphic.is_some()).count();
                assert!(painted >= 1, "the open viewport should still show formulas");
                assert!(
                    painted * 3 < formulas.len(),
                    "painted {painted} of {}",
                    formulas.len()
                );
                assert!(formulas.last().unwrap().graphic.is_none());
                assert!(
                    crate::native_graphics::Service::get(cx).raster_count() * 3 < formulas.len()
                );
                assert_eq!(pane.editor.read(cx).value().as_ref(), source);
            })
            .unwrap();
        let last = handle
            .update(&mut visual, |pane, _, cx| {
                let last = pane.live_objects.last().unwrap().source.start;
                pane.editor
                    .update(cx, |state, cx| state.reveal_offset(last, cx));
                last
            })
            .unwrap();
        for _ in 0..16 {
            visual.run_until_parked();
            visual.update(|w, cx| w.draw(cx).clear(cx));
        }
        let selector = Box::leak(format!("live-object-{last}").into_boxed_str());
        assert!(
            visual.debug_bounds(selector).is_some(),
            "scrolling must paint newly visible objects"
        );
        handle
            .update(&mut visual, |pane, _, cx| {
                assert_eq!(pane.editor.read(cx).value().as_ref(), source);
            })
            .unwrap();
    }

    #[gpui::test]
    fn unrecognized_html_does_not_flicker_when_other_text_is_edited(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let source = "其他段落\n\n硬契约在启动 prompt 的 <user-context> 中，agents[i].durable_context 保持原文。";
        let handle = cx.add_window(|w, cx| EditorPane::new(source, w, cx));
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        for _ in 0..8 {
            visual.run_until_parked();
            visual.update(|w, cx| w.draw(cx).clear(cx));
        }
        handle
            .update(&mut visual, |pane, window, cx| {
                let tag = source.find("<user-context>").unwrap();
                assert!(
                    pane.editor.read(cx).display_objects().iter().all(|object| {
                        object.source.end <= tag
                            || object.source.start >= tag + "<user-context>".len()
                    }),
                    "the custom element must stay source, not a live widget"
                );
                pane.editor.update(cx, |state, cx| {
                    state.set_selected_range(0..0, cx);
                    state.replace_text_in_range(None, "新增", window, cx);
                });
                pane.update_presentation(cx);
                let current = pane.editor.read(cx).value();
                assert!(current.contains("<user-context>"));
                let tag = current.find("<user-context>").unwrap();
                assert!(
                    pane.editor.read(cx).display_objects().iter().all(|object| {
                        object.source.end <= tag
                            || object.source.start >= tag + "<user-context>".len()
                    }),
                    "editing elsewhere must not install or remove a widget over the tag"
                );
                assert!(pane.editor.read(cx).concealed_ranges().iter().all(|range| {
                    range.end <= tag || range.start >= tag + "<user-context>".len()
                }));
            })
            .unwrap();
    }

    #[gpui::test]
    fn footnotes_keep_geometry_and_hidden_rows_during_unrelated_edits(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let source = "top\n\nA[^n] B^[中文]\n\ntail\n\n[^n]: definition";
        let handle = cx.add_window(|w, cx| EditorPane::new(source, w, cx));
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        for _ in 0..10 {
            visual.run_until_parked();
            visual.update(|w, cx| w.draw(cx).clear(cx));
        }
        let original = handle
            .update(&mut visual, |pane, window, cx| {
                let original = pane.live_objects.clone();
                assert!(original.iter().any(|w| matches!(w.role, Role::Footer(_))));
                for inserted in ["中文😀\n", "more "] {
                    pane.editor.update(cx, |state, cx| {
                        state.set_selected_range(0..0, cx);
                        state.replace_text_in_range(None, inserted, window, cx);
                    });
                    pane.update_presentation(cx);
                    let current = pane.editor.read(cx).value();
                    let shift = current.len() - source.len();
                    assert_eq!(
                        pane.editor.read(cx).display_objects().len(),
                        original.iter().filter(|w| w.role != Role::Hidden).count()
                    );
                    assert!(!pane.editor.read(cx).concealed_lines().is_empty());
                    for (before, after) in original.iter().zip(&pane.live_objects) {
                        assert!(after.document.source_matches(&pane.current_path, &current));
                        assert_eq!(
                            after.source,
                            before.source.start + shift..before.source.end + shift
                        );
                        assert_eq!((after.width, after.height), (before.width, before.height));
                        assert_eq!(after.view, before.view);
                    }
                }
                original
            })
            .unwrap();
        for _ in 0..6 {
            visual.run_until_parked();
            visual.update(|w, cx| w.draw(cx).clear(cx));
        }
        handle
            .update(&mut visual, |pane, window, cx| {
                for (before, after) in original.iter().zip(&pane.live_objects) {
                    assert_eq!(
                        after.view, before.view,
                        "background completion replaced an unchanged view"
                    );
                    assert_eq!((after.width, after.height), (before.width, before.height));
                }
                // A changed definition must never leave its old footer active.
                let current = pane.editor.read(cx).value();
                let at = current.find("definition").unwrap();
                pane.editor.update(cx, |state, cx| {
                    state.set_selected_range(at..at + "definition".len(), cx);
                    state.replace_text_in_range(None, "changed", window, cx);
                    state.set_selected_range(0..0, cx);
                });
                pane.update_presentation(cx);
                let footer = pane
                    .live_objects
                    .iter()
                    .find(|w| matches!(w.role, Role::Footer(_)))
                    .unwrap();
                assert!(
                    !pane
                        .editor
                        .read(cx)
                        .display_objects()
                        .iter()
                        .any(|o| o.source == footer.source)
                );
            })
            .unwrap();
    }

    #[gpui::test]
    fn live_footnotes_share_numbering_render_footer_and_open_inline_editor(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let source = "# top\n\nA^[短] B[^named] C^[中文 **粗体**]\n\n尾部\n\n[^named]: 命名定义";
        let handle = cx.add_window(|w, cx| EditorPane::new(source, w, cx));
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        for _ in 0..8 {
            visual.run_until_parked();
            visual.update(|w, cx| w.draw(cx).clear(cx));
        }
        handle
            .update(&mut visual, |pane, _, cx| {
                let footer = pane
                    .live_objects
                    .iter()
                    .find(|w| matches!(w.role, Role::Footer(_)))
                    .unwrap();
                footer.view.update(cx, |s, cx| {
                    s.select_all(cx);
                    let text = s.selected_text();
                    assert!(
                        text.contains("1. 短")
                            && text.contains("2. 命名定义")
                            && text.contains("3. 中文 粗体"),
                        "{text:?}"
                    );
                    assert!(
                        !text.contains("A1"),
                        "hidden body should not repeat: {text:?}"
                    );
                });
                assert!(!pane.editor.read(cx).concealed_lines().is_empty());
                assert_eq!(pane.editor.read(cx).value().as_ref(), source);
            })
            .unwrap();
        let start = source.find("^[短]").unwrap();
        let selector = Box::leak(format!("live-object-{start}").into_boxed_str());
        let point = visual.debug_bounds(selector).unwrap().center();
        visual.simulate_click(point, Modifiers::default());
        visual.run_until_parked();
        handle
            .update(&mut visual, |pane, _, cx| {
                assert!(pane.footnote_edit.is_some());
                assert_eq!(pane.editor.read(cx).value().as_ref(), source);
            })
            .unwrap();
    }

    #[gpui::test]
    fn table_gap_belongs_to_the_document_and_not_the_live_widget(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let table = "| 项目 | 值 |\n| --- | --- |\n| 水温 | 12 |";
        let source = format!("记录\n\n{table}\n\n{table}");
        let first = source.find(table).unwrap();
        let last = source.rfind(table).unwrap();
        let handle = cx.add_window(|w, cx| EditorPane::new(&source, w, cx));
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.simulate_resize(size(px(600.), px(640.)));
        let [live, reading] = [false, true].map(|reading| {
            handle
                .update(&mut visual, |pane, _, cx| {
                    pane.reading = reading;
                    pane.font_size = 20.;
                    cx.notify();
                })
                .unwrap();
            for _ in 0..6 {
                visual.run_until_parked();
                visual.update(|w, cx| w.draw(cx).clear(cx));
            }
            handle
                .update(&mut visual, |pane, _, cx| {
                    [first, last].map(|offset| {
                        if reading {
                            pane.preview.read(cx).bounds_for_source_offset(offset)
                        } else {
                            pane.editor.read(cx).display_object_bounds(offset as u64)
                        }
                        .expect("visible table")
                        .size
                        .height
                    })
                })
                .unwrap()
        });
        assert_eq!(reading[0] - reading[1], px(20.));
        assert_eq!(live, [reading[1]; 2]);
    }

    #[gpui::test]
    fn full_width_table_leaves_one_blank_line_before_quote(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for ending in ["\n", "\r\n"] {
            let source = [
                "正文",
                "",
                "| 挑战 | 应对策略 |",
                "| --- | --- |",
                "| 上下文 | 检查调用方 |",
                "| 评测 | 验证结果 |",
                "",
                "> 引用",
            ]
            .join(ending);
            let table = source.find('|').unwrap();
            let quote = source.find('>').unwrap();
            let handle = cx.add_window(|w, cx| EditorPane::new(&source, w, cx));
            let mut visual = VisualTestContext::from_window(handle.into(), cx);
            for width in [800., 480.] {
                visual.simulate_resize(size(px(width), px(600.)));
                for _ in 0..4 {
                    visual.run_until_parked();
                    visual.update(|w, cx| w.draw(cx).clear(cx));
                }
                handle
                    .update(&mut visual, |pane, _, cx| {
                        let editor = pane.editor.read(cx);
                        let bounds = editor.display_object_bounds(table as u64).unwrap();
                        let next = editor.range_to_bounds(&(quote..quote)).unwrap();
                        assert_eq!(
                            next.top() - bounds.bottom(),
                            editor.line_height().unwrap(),
                            "ending={ending:?}, width={width}"
                        );
                        assert_eq!(editor.value().as_ref(), source);
                    })
                    .unwrap();
            }
        }
    }

    #[gpui::test]
    fn live_objects_measure_reveal_selection_and_leave_copy_and_undo_as_source(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let source = "# 正文\n\nbefore $\\frac{1}{2}$ after\n\n| a | b |\n| --- | --- |\n| 中文 | **加粗** |\n\n> [!note]+ 提示\n> - [ ] 任务\n\n```mermaid\nflowchart TD\nA[开始] --> B[结束]\n```\n\n尾部";
        let handle = cx.add_window(|w, cx| EditorPane::new(source, w, cx));
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        for _ in 0..8 {
            visual.run_until_parked();
            visual.update(|w, cx| w.draw(cx).clear(cx));
        }
        let table = source.find("| a |").unwrap();
        let selector = Box::leak(format!("live-object-{table}").into_boxed_str());
        let bounds = visual.debug_bounds(selector).unwrap();
        visual.simulate_click(bounds.center(), Modifiers::default());
        for _ in 0..3 {
            visual.run_until_parked();
            visual.update(|w, cx| w.draw(cx).clear(cx));
        }
        handle
            .update(&mut visual, |pane, _, cx| {
                assert_eq!(pane.editor.read(cx).selected_range(), table..table);
                assert_eq!(pane.editor.read(cx).value().as_ref(), source);
                pane.editor
                    .update(cx, |s, cx| s.set_selected_range(0..0, cx));
                pane.update_presentation(cx);
            })
            .unwrap();
        for _ in 0..3 {
            visual.run_until_parked();
            visual.update(|w, cx| w.draw(cx).clear(cx));
        }
        handle
            .update(&mut visual, |pane, _, cx| {
                assert_eq!(pane.live_objects.len(), 4);
                assert_eq!(pane.editor.read(cx).display_objects().len(), 4);
                for widget in &pane.live_objects {
                    assert!(
                        widget.width > 1. && widget.height >= pane.font_size * 1.5,
                        "{}x{}",
                        widget.width,
                        widget.height
                    );
                }
                assert!(pane.live_objects.iter().any(|w| w.height > 50.));
                let table = source.find("| a |").unwrap();
                pane.editor
                    .update(cx, |s, cx| s.set_selected_range(table..table, cx));
                pane.update_presentation(cx);
                assert!(
                    !pane
                        .editor
                        .read(cx)
                        .display_objects()
                        .iter()
                        .any(|o| o.source.start == table)
                );
                pane.editor
                    .update(cx, |s, cx| s.set_selected_range(0..source.len(), cx));
                pane.update_presentation(cx);
                assert!(pane.editor.read(cx).display_objects().is_empty());
                assert_eq!(pane.editor.read(cx).selected_text().to_string(), source);
                assert_eq!(pane.editor.read(cx).value().as_ref(), source);
                pane.live = false;
                pane.update_presentation(cx);
                assert!(pane.editor.read(cx).concealed_ranges().is_empty());
            })
            .unwrap();
    }
}
