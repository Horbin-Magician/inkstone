//! Versioned parsing, decorations, and live preview projection.

use super::*;
use std::sync::atomic::Ordering;

impl EditorPane {
    pub(super) fn update_presentation(&mut self, cx: &mut Context<Self>) {
        let _span =
            inkstone_core::performance::span(inkstone_core::performance::Stage::PresentationUpdate);
        let state = self.editor.read(cx);
        if state.is_composing() {
            if self.projection_job.take().is_some() {
                // A cancelled initial/context projection must be rescheduled even
                // when IME cancellation restores exactly the previous text.
                self.parsed_context_revision = self.context_revision.wrapping_sub(1);
            }
            // The component rebases prepared objects during preedit. Keep their
            // geometry and widget resources until the candidate is committed.
            let text = state.value();
            self.rebase_composing_overlays(&text);
            self.last_presentation = None;
            return;
        }
        // Blink and geometry notifications do not change the document. The
        // component revision also covers silent set_value, undo and IME edits.
        let input_revision = (self.editor.entity_id(), state.text_revision());
        let text = if self.parse_input_revision == Some(input_revision) {
            self.parse_source.clone()
        } else {
            state.value()
        };
        self.parse_input_revision = Some(input_revision);
        let selections = state.selected_ranges();
        let search_query = state
            .search_session()
            .is_active()
            .then(|| state.search_session().query.clone());
        let search_matches = state.search_session().matcher.matched_ranges();
        if self.parse_source != text || self.parsed_context_revision != self.context_revision {
            self.projection_job = None;
            self.pending_live_anchor = None;
            let initial_parse = self.parse_revision == 0;
            // Present only syntax for the current text. Dropping edited spans or
            // task markers while awaiting a background parse exposes source for
            // one frame on every keystroke (including spaces and punctuation).
            // Keep the initial load asynchronous so opening a note retains its
            // existing layout/focus initialization order. Subsequent edits must
            // never pass through that unstyled loading state.
            // Reference/appearance changes need a new reading projection, but
            // source-only syntax, spans and metadata remain valid. A pending
            // initial parse still needs synchronous syntax when superseded.
            if !initial_parse
                && self
                    .syntax_snapshot
                    .as_ref()
                    .is_none_or(|snapshot| snapshot.source.as_ref() != text.as_ref())
            {
                let snapshot = Arc::new(
                    self.syntax_snapshot
                        .as_ref()
                        .and_then(|snapshot| snapshot.update_block(&text))
                        .unwrap_or_else(|| inkstone_core::syntax::Snapshot::new(&text)),
                );
                self.retain_live_objects(&snapshot);
                self.spans = {
                    let _span = inkstone_core::performance::span(
                        inkstone_core::performance::Stage::EditorSpans,
                    );
                    markdown::spans_snapshot(&snapshot)
                };
                self.parsed = {
                    let _span = inkstone_core::performance::span(
                        inkstone_core::performance::Stage::EditorMetadata,
                    );
                    Rc::new(index::parse_snapshot(&snapshot))
                };
                self.syntax_snapshot = Some(snapshot);
                self.typography_ready = true;
                *self.link_cache.borrow_mut() = (text.clone(), self.parsed.clone());
            }
            self.parse_source = text.clone();
            self.parsed_context_revision = self.context_revision;
            self.parse_revision += 1;
            let revision = self.parse_revision;
            let source = text.clone();
            let references = self.reference_index.clone();
            let path = self.current_path.clone();
            let context_revision = self.context_revision;
            let cached_snapshot = self.syntax_snapshot.clone();
            let graphics = crate::native_graphics::Service::get(cx);
            let light = self.light;
            let heading_numbering = self.heading_numbering;
            let job = projection::Job::default();
            let token = job.token();
            self.projection_job = Some(job);
            let task = cx.background_executor().spawn(async move {
                let cancelled = || token.load(Ordering::Acquire);
                if cancelled() {
                    return None;
                }
                let snapshot = cached_snapshot
                    .filter(|s| s.source.as_ref() == source.as_ref())
                    .unwrap_or_else(|| Arc::new(inkstone_core::syntax::Snapshot::new(&source)));
                if cancelled() {
                    return None;
                }
                let initial = initial_parse.then(|| {
                    (
                        snapshot.clone(),
                        markdown::spans_snapshot(&snapshot),
                        index::parse_snapshot(&snapshot),
                    )
                });
                if cancelled() {
                    return None;
                }
                let mut reading = inkstone_core::rendering::reading_snapshot(
                    &references,
                    &path,
                    snapshot.clone(),
                    0..source.len(),
                );
                let fragments = inkstone_core::preview::fragments_cancellable(
                    &references,
                    &path,
                    snapshot,
                    &reading,
                    cancelled,
                )?
                .into_iter()
                .map(|mut fragment| {
                    if cancelled() {
                        return None;
                    }
                    if heading_numbering
                        && matches!(
                            fragment.candidate.role,
                            inkstone_core::preview::Role::Content
                        )
                    {
                        fragment.document.number_headings();
                    }
                    let measured = fragment
                        .graphic
                        .as_ref()
                        .map(|(kind, source)| graphics.measure_only(*kind, source, light));
                    Some((fragment, measured))
                })
                .collect::<Option<Vec<_>>>()?;
                if heading_numbering {
                    reading.number_headings();
                }
                (!cancelled()).then_some((initial, reading, fragments))
            });
            self.parse_task = Some(cx.spawn(async move |this, cx| {
                let Some((initial, reading, fragments)) = task.await else {
                    return;
                };
                let _ = this.update(cx, |this, cx| {
                    if this.editor.read(cx).is_composing()
                        || this.parse_revision != revision
                        || this.context_revision != context_revision
                        || ((
                            this.editor.entity_id(),
                            this.editor.read(cx).text_revision(),
                        ) != input_revision
                            && this.editor.read(cx).value() != this.parse_source)
                    {
                        return;
                    }
                    this.projection_job = None;
                    if let Some((snapshot, spans, parsed)) = initial {
                        this.syntax_snapshot = Some(snapshot);
                        this.spans = spans;
                        this.parsed = Rc::new(parsed);
                        this.typography_ready = true;
                        *this.link_cache.borrow_mut() =
                            (this.parse_source.clone(), this.parsed.clone());
                    }
                    this.editor.update(cx, |state, cx| {
                        state.apply_highlighter_fold_candidates(
                            this.parsed
                                .fold_ranges(this.fold_headings, this.fold_indentation)
                                .iter()
                                .map(|r| gpui_component::input::FoldRange::new(r.start, r.end))
                                .collect(),
                            cx,
                        )
                    });
                    this.preview
                        .update(cx, |state, cx| state.set_text(&reading.markdown, cx));
                    this.rendered = Arc::new(reading);
                    this.install_live_objects(fragments, cx);
                    this.last_presentation = None;
                    cx.notify();
                });
            }));
        }
        let key = PresentationSnapshot {
            reading: self.reading,
            text: text.clone(),
            selections: selections.clone(),
            live: self.live,
            light: self.light,
            search: search_query.clone(),
            text_font: self.text_font.clone(),
            font_size: self.font_size,
            line_spacing: self.line_spacing,
        };
        if self.last_presentation.as_ref() == Some(&key) {
            return;
        }
        self.last_presentation = Some(key);
        self.overlay_source = text.clone();
        let mut decorations = Vec::new();
        let mut concealed = vec![];
        let mut quote_markers = vec![];
        let mut concealed_lines = vec![];
        self.live_quotes.clear();
        self.live_quote_indents.clear();
        self.live_rules.clear();
        self.live_lists.clear();
        if self.live {
            // Apply the quote's inherited foreground before inline styles so links,
            // code and headings retain their own colors, as in the reading view.
            for span in &self.spans {
                if matches!(span.kind, Kind::QuoteMarker | Kind::QuoteContinuation) {
                    decorations.push(TextDecoration::new(
                        span.source.clone(),
                        HighlightStyle {
                            color: Some(crate::theme::palette(self.light).muted.into()),
                            ..Default::default()
                        },
                    ));
                }
            }
            for span in &self.spans {
                let style = match span.kind {
                    Kind::Comment => continue,
                    Kind::Rule => {
                        let revealed = selections.iter().any(|selection| span.active(selection))
                            || search_query.is_some()
                                && search_matches
                                    .get(
                                        search_matches
                                            .partition_point(|r| r.end <= span.content.start),
                                    )
                                    .is_some_and(|r| r.start < span.content.end);
                        if !revealed {
                            concealed.push(span.content.clone());
                            self.live_rules.push(span.content.clone());
                        }
                        continue;
                    }
                    Kind::ListMarker => {
                        // Task widgets own their entire prefix, including the bullet.
                        if self.parsed.tasks.iter().any(|task| {
                            task.start <= span.content.start
                                && span.content.end <= task.marker.start
                        }) {
                            continue;
                        }
                        let revealed = selections.iter().any(|selection| span.active(selection))
                            || search_query.is_some()
                                && search_matches
                                    .get(
                                        search_matches
                                            .partition_point(|r| r.end <= span.content.start),
                                    )
                                    .is_some_and(|r| r.start < span.content.end);
                        if !revealed {
                            self.live_lists.push(span.content.clone());
                        }
                        continue;
                    }
                    Kind::QuoteContinuation => {
                        self.live_quotes.push(span.source.clone());
                        self.live_quote_indents.push(
                            live_quotes::list_indent(self.quote_rem_size) * span.list_depth as f32,
                        );
                        continue;
                    }
                    Kind::QuoteMarker => {
                        // Editing the body must not reveal the quote prefix.
                        let revealed = selections.iter().any(|selection| {
                            if selection.is_empty() {
                                span.content.start <= selection.start
                                    && selection.start <= span.content.end
                            } else {
                                selection.start < span.content.end
                                    && span.content.start < selection.end
                            }
                        }) || search_query.is_some()
                            && search_matches
                                .get(
                                    search_matches.partition_point(|r| r.end <= span.content.start),
                                )
                                .is_some_and(|r| r.start < span.content.end);
                        if revealed {
                            decorations.push(TextDecoration::new(
                                span.content.clone(),
                                HighlightStyle {
                                    color: Some(crate::theme::palette(self.light).muted.into()),
                                    ..Default::default()
                                },
                            ));
                        } else {
                            // Collapse the hidden marker and its optional separator.
                            quote_markers.push(span.content.clone());
                        }
                        self.live_quotes.push(span.content.start..span.source.end);
                        self.live_quote_indents.push(
                            live_quotes::list_indent(self.quote_rem_size) * span.list_depth as f32,
                        );
                        continue;
                    }
                    Kind::Heading => HighlightStyle {
                        font_weight: Some(FontWeight::BOLD),
                        color: Some(crate::theme::palette(self.light).foreground.into()),
                        ..Default::default()
                    },
                    Kind::Strong => HighlightStyle {
                        font_weight: Some(FontWeight::BOLD),
                        color: Some(crate::theme::palette(self.light).accent.into()),
                        ..Default::default()
                    },
                    Kind::Emphasis => HighlightStyle {
                        font_style: Some(FontStyle::Italic),
                        ..Default::default()
                    },
                    Kind::Strike => HighlightStyle {
                        strikethrough: Some(StrikethroughStyle {
                            thickness: px(1.),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                    Kind::Highlight => HighlightStyle {
                        background_color: Some(crate::theme::palette(self.light).highlight.into()),
                        ..Default::default()
                    },
                    Kind::Code => HighlightStyle {
                        color: Some(crate::theme::palette(self.light).foreground.into()),
                        background_color: Some(crate::theme::palette(self.light).surface.into()),
                        ..Default::default()
                    },
                    Kind::WikiLink | Kind::Link => HighlightStyle {
                        color: Some(crate::theme::palette(self.light).accent.into()),
                        ..Default::default()
                    },
                };
                decorations.push(TextDecoration::new(span.content.clone(), style));
                let search_reveals = search_query.is_some()
                    && span.markers.iter().any(|marker| {
                        search_matches
                            .get(search_matches.partition_point(|r| r.end <= marker.start))
                            .is_some_and(|r| r.start < marker.end)
                    });
                if !selections.iter().any(|selection| span.active(selection)) && !search_reveals {
                    if let Some(line) = span.setext_line(&text) {
                        concealed_lines.push(line);
                    }
                    for marker in &span.markers {
                        // Newlines remain in the source/display row map.
                        let mut start = marker.start;
                        for (i, ch) in text[marker.clone()].char_indices() {
                            if matches!(ch, '\r' | '\n') {
                                if start < marker.start + i {
                                    concealed.push(start..marker.start + i);
                                }
                                start = marker.start + i + ch.len_utf8();
                            }
                        }
                        if start < marker.end {
                            concealed.push(start..marker.end);
                        }
                    }
                }
            }
        }
        self.live_tasks.clear();
        let mut replacements: Vec<_> = concealed.into_iter().map(|range| (range, px(0.))).collect();
        replacements.extend(quote_markers.into_iter().map(|mut range| {
            if matches!(text.as_bytes().get(range.end), Some(b' ' | b'\t')) {
                range.end += 1;
            }
            // Outer rails still need room for the next level of a nested quote.
            let nested = self.live_quotes.iter().any(|quote| {
                quote.start >= range.end
                    && text[range.end..quote.start]
                        .chars()
                        .all(|ch| matches!(ch, ' ' | '\t'))
            });
            let width = if nested {
                live_quotes::inset(self.quote_rem_size)
            } else {
                px(0.)
            };
            (range, width)
        }));
        // Transparent highlights blend with the foreground; they do not hide glyphs.
        // Replace each bullet source glyph with a reserved slot for the overlay instead.
        replacements.extend(
            self.live_lists
                .iter()
                .cloned()
                .map(|range| (range, px(self.font_size * 0.6))),
        );
        if self.live && !self.parsed.tasks.is_empty() {
            let baseline: Arc<str> = self
                .rendered
                .tasks
                .iter()
                .find(|task| {
                    task.path == self.current_path && task.baseline.as_ref() == text.as_ref()
                })
                .map(|task| task.baseline.clone())
                .unwrap_or_else(|| Arc::from(text.as_ref()));
            for task in &self.parsed.tasks {
                let bracket = task.marker.start.saturating_sub(1)..task.marker.end + 1;
                if text.get(bracket.clone()).is_none() {
                    continue;
                }
                // List-item positions can include a leading tab. Keep that
                // indentation visible while replacing the bullet and checkbox.
                let prefix = text.get(task.start..bracket.start).unwrap_or_default();
                let marker_prefix = prefix.trim_start_matches([' ', '\t']);
                let marker_start = task.start + prefix.len() - marker_prefix.len();
                let unordered = marker_prefix.starts_with(['-', '*', '+']);
                let range = if unordered {
                    marker_start..bracket.end
                } else {
                    bracket
                };
                let active = selections.iter().any(|selection| {
                    if selection.is_empty() {
                        range.start <= selection.start && selection.start <= range.end
                    } else {
                        selection.start < range.end && selection.end > range.start
                    }
                });
                let search_reveals = search_query.is_some()
                    && search_matches
                        .get(search_matches.partition_point(|matched| matched.end <= range.start))
                        .is_some_and(|matched| matched.start < range.end);
                if !active && !search_reveals {
                    let inset = if unordered { self.font_size * 0.6 } else { 0. };
                    replacements.push((range.clone(), px(self.font_size + inset)));
                    self.live_tasks.push(live_tasks::TaskWidget {
                        range,
                        inset,
                        checked: task.checked,
                        target: inkstone_core::rendering::TaskTarget {
                            rendered_start: task.start,
                            path: self.current_path.clone(),
                            marker: task.marker.clone(),
                            baseline: baseline.clone(),
                        },
                    });
                }
                if matches!(text.get(task.marker.clone()), Some("x" | "X")) {
                    let start = task.marker.end + 1;
                    let end = text[start..]
                        .find(['\r', '\n'])
                        .map_or(text.len(), |offset| start + offset);
                    decorations.push(TextDecoration::new(
                        start..end,
                        HighlightStyle {
                            color: Some(crate::theme::palette(self.light).muted.into()),
                            strikethrough: Some(StrikethroughStyle {
                                thickness: px(1.),
                                ..Default::default()
                            }),
                            ..Default::default()
                        },
                    ));
                }
            }
        }
        let mut styles = if !self.live {
            Some(vec![])
        } else if self.typography_ready {
            let heading_lines: std::collections::BTreeMap<_, _> = self
                .spans
                .iter()
                .filter(|span| span.kind == Kind::Heading)
                .map(|span| (span.source.start, span.heading_line_anchors(&text)))
                .collect();
            Some(
                self.parsed
                    .headings
                    .iter()
                    .flat_map(|heading| {
                        let anchors =
                            heading_lines
                                .get(&heading.offset)
                                .cloned()
                                .unwrap_or_else(|| {
                                    text.get(heading.offset..)
                                        .and_then(|raw| raw.chars().next())
                                        .map(|ch| heading.offset..heading.offset + ch.len_utf8())
                                        .into_iter()
                                        .collect()
                                });
                        let i = usize::from(heading.level.saturating_sub(1)).min(5);
                        let scale = markdown::HEADING_SCALES[i];
                        anchors.into_iter().map(move |anchor| {
                            gpui_base::input::LineTypography::new(
                                anchor,
                                scale,
                                scale * [1.2, 1.2, 1.3, 1.4, 1.5, 1.5][i] / 1.5,
                            )
                            .with_font_weight(FontWeight::BOLD)
                        })
                    })
                    .collect(),
            )
        } else {
            None
        };
        let objects = self.active_live_objects(
            &text,
            &selections,
            if search_query.is_some() {
                &search_matches
            } else {
                &[]
            },
        );
        let object_ranges: Vec<_> = objects.iter().map(|o| o.source.clone()).collect();
        let projection = self.editor.update(cx, |s, cx| {
            s.set_display_objects(&text, objects, cx);
            s.display_projection(
                px(self.font_size * self.line_spacing),
                styles.take().unwrap_or_default(),
            )
        });
        let hidden = self.hidden_live_ranges(
            &text,
            &selections,
            if search_query.is_some() {
                &search_matches
            } else {
                &[]
            },
        );
        for range in &hidden {
            let raw = &text[range.clone()];
            if range.start > 0 {
                concealed_lines.push(range.start);
            } else {
                let end = range.start + raw.find(['\r', '\n']).unwrap_or(raw.len());
                if end > range.start {
                    replacements.push((range.start..end, px(0.)));
                }
            }
            concealed_lines.extend(
                raw.match_indices('\n')
                    .map(|(i, _)| range.start + i + 1)
                    .filter(|&i| i < range.end),
            );
        }
        let dropped: Vec<_> = self
            .live_quotes
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                object_ranges
                    .iter()
                    .any(|o| o.start <= r.start && r.end <= o.end)
            })
            .map(|(i, _)| i)
            .collect();
        for i in dropped.into_iter().rev() {
            self.live_quotes.remove(i);
            self.live_quote_indents.remove(i);
        }
        self.live_lists.retain(|r| {
            !object_ranges
                .iter()
                .any(|o| o.start <= r.start && r.end <= o.end)
        });
        self.live_rules.retain(|r| {
            !object_ranges
                .iter()
                .any(|o| o.start <= r.start && r.end <= o.end)
        });
        self.live_tasks.retain(|t| {
            !object_ranges
                .iter()
                .any(|o| o.start <= t.range.start && t.range.end <= o.end)
        });
        replacements.retain(|(r, _)| {
            !projection
                .replacements
                .iter()
                .any(|(o, _)| r.start < o.end && o.start < r.end)
        });
        replacements.extend(projection.replacements);
        concealed_lines.extend(projection.hidden_lines);
        let mut typography = projection.typography;
        // Reserve quote rails inside the text viewport on every visual row.
        let mut quote_lines = std::collections::BTreeSet::new();
        for range in &self.live_quotes {
            let start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
            if !quote_lines.insert(start) {
                continue;
            }
            let end = text[start..].find('\n').map_or(text.len(), |i| start + i);
            let padding = live_quotes::inset(self.quote_rem_size);
            if let Some(style) = typography
                .iter_mut()
                .find(|style| (start..end).contains(&style.source_anchor().start))
            {
                *style = style.clone().with_left_padding(padding);
            } else if start < end {
                typography.push(
                    gpui_base::input::LineTypography::new(start..end, 1., 1.)
                        .with_left_padding(padding),
                );
            }
        }
        self.prepare_heading_labels(&text, &object_ranges, &mut typography, cx);
        styles = Some(typography);
        let was_visible = self.last_geometry.is_some_and(|(_, visible)| visible);
        if let Some(styles) = styles
            && self
                .editor
                .update(cx, |s, cx| s.set_line_typography(styles, cx))
            && was_visible
        {
            self.reveal_after_concealment = true;
        }
        for span in self.spans.iter().filter(|span| span.kind == Kind::Comment) {
            decorations.push(TextDecoration::new(
                span.source.clone(),
                HighlightStyle {
                    color: Some(crate::theme::palette(self.light).muted.into()),
                    ..Default::default()
                },
            ));
        }
        self.decorations.set(decorations, cx);
        if self
            .editor
            .update(cx, |s, cx| s.set_concealed_lines(concealed_lines, cx))
            && was_visible
        {
            self.reveal_after_concealment = true;
        }
        let was_visible = self.last_geometry.is_some_and(|(_, visible)| visible);
        if self.editor.update(cx, |s, cx| {
            s.set_concealed_ranges_with_widths(replacements, cx)
        }) && (was_visible || search_query.is_some())
        {
            self.reveal_after_concealment = true;
        }
    }
}

impl EditorPane {
    fn rebase_composing_overlays(&mut self, text: &SharedString) {
        let old = &self.overlay_source;
        if old == text {
            return;
        }
        // Preedit may change several times between frames. Compare against the
        // last displayed text, using character boundaries for UTF-8 offsets.
        let start: usize = old
            .chars()
            .zip(text.chars())
            .take_while(|(a, b)| a == b)
            .map(|(ch, _)| ch.len_utf8())
            .sum();
        let suffix: usize = old[start..]
            .chars()
            .rev()
            .zip(text[start..].chars().rev())
            .take_while(|(a, b)| a == b)
            .map(|(ch, _)| ch.len_utf8())
            .sum();
        let end = old.len() - suffix;
        let new_end = text.len() - suffix;
        let delta = new_end as isize - end as isize;
        let rebase = |range: &mut std::ops::Range<usize>| {
            if range.end <= start {
                true
            } else if range.start >= end {
                *range = range.start.checked_add_signed(delta).unwrap()
                    ..range.end.checked_add_signed(delta).unwrap();
                true
            } else {
                false
            }
        };
        self.heading_labels
            .retain_mut(|label| rebase(&mut label.anchor));
        self.live_lists.retain_mut(rebase);
        self.live_rules.retain_mut(rebase);
        self.live_tasks.retain_mut(|task| rebase(&mut task.range));
        // Quote borders cover the whole line, including the composing text.
        // Indent follows the marker and does not move during preedit.
        let mut index = 0;
        self.live_quotes.retain_mut(|range| {
            let keep = if range.start <= start && end <= range.end {
                range.end = range.end.checked_add_signed(delta).unwrap();
                true
            } else {
                rebase(range)
            };
            if keep {
                index += 1;
            } else if index < self.live_quote_indents.len() {
                self.live_quote_indents.remove(index);
            }
            keep
        });
        self.overlay_source = text.clone();
    }
}
