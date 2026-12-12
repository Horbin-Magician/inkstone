//! Filename ranking and bounded, ordered full-text search.

use super::{Index, IndexedNote, SearchHit};
use crate::search::LineCursor;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// Sorted notes from one immutable snapshot. A complete order can serve
/// subsequent queries with the same index and sort settings.
#[derive(Clone)]
pub struct SearchOrder(Arc<[(PathBuf, Arc<IndexedNote>, bool)]>);

impl SearchOrder {
    pub fn cursor(&self, query: crate::search::Query) -> SearchCursor {
        SearchCursor {
            query,
            order: self.clone(),
            position: 0,
            lines: LineCursor::default(),
            complete: true,
            reuse_matches: false,
        }
    }
}

/// Remaining candidates in display order. Only a note spanning the page
/// boundary may need its earlier matching lines examined again.
pub struct SearchCursor {
    query: crate::search::Query,
    order: SearchOrder,
    position: usize,
    complete: bool,
    reuse_matches: bool,
    lines: LineCursor,
}

impl SearchCursor {
    pub fn complete_order(&self) -> Option<SearchOrder> {
        self.complete.then(|| self.order.clone())
    }

    pub fn next_hits(
        &mut self,
        limit: usize,
        cancelled: impl Fn() -> bool,
    ) -> Option<Vec<SearchHit>> {
        let query = &self.query;
        let mut hits = Vec::new();
        while hits.len() < limit {
            if cancelled() {
                return None;
            }
            let Some((path, note, matched)) = self.order.0.get(self.position) else {
                break;
            };
            if self.lines.last_line > 0
                || (self.reuse_matches && *matched)
                || query.matches(path, &note.text)
            {
                let before = hits.len();
                append_note_hits(
                    query,
                    path,
                    note,
                    &mut self.lines,
                    limit - before,
                    &mut hits,
                );
                if hits.len() == limit {
                    self.lines.last_line = hits.last().expect("page is nonempty").line;
                    break;
                }
            }
            self.position += 1;
            self.lines = LineCursor::default();
        }
        (!cancelled()).then_some(hits)
    }
}

impl Index {
    pub fn filenames(&self, query: &str) -> Vec<SearchHit> {
        self.filenames_cancellable(query, || false)
            .unwrap_or_default()
    }
    /// None means cancelled; never expose partial results from an obsolete query.
    pub fn filenames_cancellable(
        &self,
        query: &str,
        cancelled: impl Fn() -> bool,
    ) -> Option<Vec<SearchHit>> {
        let _span = crate::performance::span(crate::performance::Stage::FilenameSearch);
        if cancelled() {
            return None;
        }
        let query = query.trim().to_lowercase();
        let normalized_query = query.replace('\\', "/");
        let queries = std::iter::once(query.as_str())
            .chain((normalized_query != query).then_some(normalized_query.as_str()));
        let mut matches = Vec::new();
        for (path_key, path) in self
            .by_path
            .iter()
            .flat_map(|(key, paths)| paths.iter().map(move |path| (key, path)))
        {
            if cancelled() {
                return None;
            }
            let file = path_key.rsplit('/').next().unwrap_or(path_key);
            let stem = file.strip_suffix(".md").unwrap_or(file);
            let mut best = queries
                .clone()
                .filter_map(|query| {
                    if stem == query {
                        Some(0)
                    } else if stem.starts_with(query) {
                        Some(2)
                    } else if path_key.contains(query) {
                        Some(4)
                    } else {
                        None
                    }
                })
                .min()
                .map(|rank| (rank, None));
            let Some(note) = self.notes.get(path) else {
                continue;
            };
            for alias in &note.parsed.aliases {
                let name = alias.to_lowercase();
                let Some(rank) = queries
                    .clone()
                    .filter_map(|query| {
                        if name == query {
                            Some(1)
                        } else if name.starts_with(query) {
                            Some(3)
                        } else if name.contains(query) {
                            Some(5)
                        } else {
                            None
                        }
                    })
                    .min()
                else {
                    continue;
                };
                if best.as_ref().is_none_or(|(old, _)| rank < *old) {
                    best = Some((rank, Some(alias)));
                }
            }
            if let Some((rank, display_name)) = best {
                matches.push((rank, path_key, path, display_name));
            }
        }
        if cancelled() {
            return None;
        }
        let compare =
            |a: &(u8, &String, &std::path::PathBuf, Option<&String>),
             b: &(u8, &String, &std::path::PathBuf, Option<&String>)| {
                a.0.cmp(&b.0)
                    .then_with(|| a.1.cmp(b.1))
                    .then_with(|| a.2.cmp(b.2))
            };
        // Rank only the visible prefix and allocate owned hits for that prefix.
        if matches.len() > 200 {
            matches.select_nth_unstable_by(200, compare);
            matches.truncate(200);
        }
        matches.sort_unstable_by(compare);
        if cancelled() {
            return None;
        }
        Some(
            matches
                .into_iter()
                .map(|(_, _, path, display_name)| SearchHit {
                    path: path.clone(),
                    display_name: display_name.cloned(),
                    offset: 0,
                    match_end: 0,
                    line: 1,
                    excerpt: String::new(),
                    highlights: vec![],
                    title_highlights: vec![],
                })
                .collect(),
        )
    }
    #[cfg(test)]
    pub(crate) fn search(&self, query: &str) -> Vec<SearchHit> {
        self.try_search(query).unwrap_or_default()
    }
    #[cfg(test)]
    pub(super) fn try_search(&self, query: &str) -> Result<Vec<SearchHit>, String> {
        self.search_with_case(query, false)
    }
    #[cfg(test)]
    pub(super) fn search_with_case(
        &self,
        query: &str,
        case_sensitive: bool,
    ) -> Result<Vec<SearchHit>, String> {
        self.search_ordered(
            query,
            case_sensitive,
            crate::file_order::SortBy::Name,
            false,
        )
    }
    #[cfg(test)]
    pub(super) fn search_ordered(
        &self,
        query: &str,
        case_sensitive: bool,
        by: crate::file_order::SortBy,
        descending: bool,
    ) -> Result<Vec<SearchHit>, String> {
        self.search_limited(query, case_sensitive, by, descending, 200)
    }
    pub fn search_limited(
        &self,
        query: &str,
        case_sensitive: bool,
        by: crate::file_order::SortBy,
        descending: bool,
        limit: usize,
    ) -> Result<Vec<SearchHit>, String> {
        self.search_limited_cancellable(query, case_sensitive, by, descending, limit, || false)
            .map(Option::unwrap_or_default)
    }
    /// Cancellation is checked between notes and around ordering. A single note
    /// match is atomic; this does not interrupt a regex already examining it.
    pub fn search_limited_cancellable(
        &self,
        query: &str,
        case_sensitive: bool,
        by: crate::file_order::SortBy,
        descending: bool,
        limit: usize,
        cancelled: impl Fn() -> bool,
    ) -> Result<Option<Vec<SearchHit>>, String> {
        if cancelled() {
            return Ok(None);
        }
        if limit == 0 {
            return Ok(Some(vec![]));
        }
        let query = crate::search::Query::parse_with_case(query, case_sensitive)?;
        Ok(self.search_parsed_cancellable(&query, by, descending, limit, cancelled))
    }

    /// Search a query that the caller has already parsed for syntax feedback.
    pub fn search_parsed_cancellable(
        &self,
        query: &crate::search::Query,
        by: crate::file_order::SortBy,
        descending: bool,
        limit: usize,
        cancelled: impl Fn() -> bool,
    ) -> Option<Vec<SearchHit>> {
        let _span = crate::performance::span(crate::performance::Stage::FulltextSearch);
        if limit == 0 {
            return (!cancelled()).then(Vec::new);
        }
        let mut hits = vec![];
        let notes = self.search_candidates(query, by, descending, limit, &cancelled)?;
        for (path, note, matched) in notes {
            if cancelled() {
                return None;
            }
            if !matched && !query.matches(path, &note.text) {
                continue;
            }
            let remaining = limit - hits.len();
            append_note_hits(
                query,
                path,
                note,
                &mut LineCursor::default(),
                remaining,
                &mut hits,
            );
            if hits.len() == limit {
                return (!cancelled()).then_some(hits);
            }
        }
        (!cancelled()).then_some(hits)
    }
    /// Prepare once when the caller will request successive pages.
    pub fn search_cursor(
        &self,
        query: crate::search::Query,
        by: crate::file_order::SortBy,
        descending: bool,
        limit: usize,
        cancelled: impl Fn() -> bool,
    ) -> Option<SearchCursor> {
        let notes = self.search_candidates(&query, by, descending, limit, &cancelled)?;
        let complete = notes.len() == self.notes.len();
        Some(SearchCursor {
            query,
            complete,
            reuse_matches: true,
            position: 0,
            order: SearchOrder(
                notes
                    .into_iter()
                    .map(|(path, note, matched)| (path.clone(), note.clone(), matched))
                    .collect(),
            ),
            lines: LineCursor::default(),
        })
    }

    fn search_candidates(
        &self,
        query: &crate::search::Query,
        by: crate::file_order::SortBy,
        descending: bool,
        limit: usize,
        cancelled: &impl Fn() -> bool,
    ) -> Option<Vec<(&PathBuf, &Arc<IndexedNote>, bool)>> {
        // Before reaching the cap, discard nonmatches without sorting them.
        // Once enough documents match, defer the rest of the matching until
        // after sorting so common queries can stop early. Every matching note
        // produces at least one hit, including metadata-only matches.
        let mut confirmed = 0;
        let mut notes = Vec::new();
        for (path, note) in &self.notes {
            if cancelled() {
                return None;
            }
            if confirmed == limit {
                notes.push((path, note, false));
            } else if query.matches(path, &note.text) {
                confirmed += 1;
                notes.push((path, note, true));
            }
        }
        if cancelled() {
            return None;
        }
        notes.sort_by(|(a, an, _), (b, bn, _)| {
            crate::file_order::compare(
                (&a.to_string_lossy(), false, an.times),
                (&b.to_string_lossy(), false, bn.times),
                by,
                descending,
            )
        });
        Some(notes)
    }
}

fn append_note_hits(
    query: &crate::search::Query,
    path: &Path,
    note: &IndexedNote,
    lines: &mut LineCursor,
    limit: usize,
    hits: &mut Vec<SearchHit>,
) {
    let title_highlights = lines
        .title
        .get_or_insert_with(|| query.title_highlights(path, &note.text))
        .clone();
    let before = hits.len();
    for found in query.matching_lines_after(path, &note.text, lines, limit) {
        hits.push(SearchHit {
            path: path.to_owned(),
            display_name: None,
            offset: found.offset,
            match_end: found.match_end,
            line: found.line,
            excerpt: note.text[found.range].to_string(),
            highlights: found.highlights,
            title_highlights: title_highlights.clone(),
        });
    }
    if lines.last_line == 0 && hits.len() == before {
        // Any body match already produced a line hit. Metadata-only
        // matches use the first line without running the query again.
        hits.push(SearchHit {
            path: path.to_owned(),
            display_name: None,
            offset: 0,
            match_end: 0,
            line: 1,
            excerpt: note
                .text
                .chars()
                .take_while(|ch| *ch != '\n')
                .take(120)
                .collect(),
            highlights: vec![],
            title_highlights,
        });
    }
}

#[cfg(test)]
mod cancellation_tests {
    use super::*;
    use crate::file_order::SortBy;
    use std::cell::Cell;

    #[test]
    fn cached_order_rechecks_matches_and_preserves_line_boundaries() {
        let mut index = Index::default();
        index.update_many([
            ("a2.md".into(), "both\n中文\n中文\n中文".into()),
            ("a10.md".into(), "both\nother".into()),
            ("a1.md".into(), "both\n中文".into()),
        ]);
        for descending in [true, false] {
            let order = index
                .search_cursor(
                    crate::search::Query::parse("both").unwrap(),
                    SortBy::Name,
                    descending,
                    1,
                    || false,
                )
                .unwrap()
                .complete_order()
                .unwrap();
            for term in ["中文", "file:a", "absent"] {
                let mut cursor = order.cursor(crate::search::Query::parse(term).unwrap());
                let expected = index
                    .search_limited(term, false, SortBy::Name, descending, 100)
                    .unwrap();
                let mut actual = vec![];
                loop {
                    let page = cursor.next_hits(2, || false).unwrap();
                    if page.is_empty() {
                        break;
                    }
                    actual.extend(page);
                }
                let positions = |items: Vec<SearchHit>| {
                    items
                        .into_iter()
                        .map(|hit| (hit.path, hit.line, hit.offset, hit.excerpt, hit.highlights))
                        .collect::<Vec<_>>()
                };
                assert_eq!(positions(actual), positions(expected));
            }
            let sparse = index
                .search_cursor(
                    crate::search::Query::parse("other").unwrap(),
                    SortBy::Name,
                    descending,
                    200,
                    || false,
                )
                .unwrap();
            assert!(sparse.complete_order().is_none());
        }
    }

    #[test]
    fn page_boundaries_preserve_unicode_scopes_and_multiline_matches() {
        let mut index = Index::default();
        index.update(
            "a.md".into(),
            "中文 ABC\nabc 中文\n中文 abc\nABC\nabc\n".into(),
        );
        for term in [
            "abc",
            "中文 OR abc",
            "line:(中文 abc)",
            r"/(?m)^abc/",
            r"/abc\nabc/",
            "file:a",
            "ABC",
        ] {
            let expected = index
                .search_limited(term, false, SortBy::Name, false, 100)
                .unwrap();
            let mut cursor = index
                .search_cursor(
                    crate::search::Query::parse(term).unwrap(),
                    SortBy::Name,
                    false,
                    1,
                    || false,
                )
                .unwrap();
            for hit in expected {
                let page = cursor.next_hits(1, || false).unwrap();
                assert_eq!(page.len(), 1, "{term}");
                let found = &page[0];
                assert_eq!(
                    (
                        found.line,
                        found.offset,
                        found.match_end,
                        &found.highlights,
                        &found.excerpt
                    ),
                    (
                        hit.line,
                        hit.offset,
                        hit.match_end,
                        &hit.highlights,
                        &hit.excerpt
                    ),
                    "{term}"
                );
            }
            assert!(cursor.next_hits(1, || false).unwrap().is_empty(), "{term}");
        }
    }

    #[test]
    fn obsolete_queries_stop_scanning_without_partial_hits() {
        let mut index = Index::default();
        for i in 0..32 {
            index.update(
                format!("{i:02}.md").into(),
                "中文😀 first\n中文 second".into(),
            );
        }
        for stop_after in [8, 35] {
            let checked = Cell::new(0);
            let hits = index
                .search_limited_cancellable("中文", false, SortBy::Name, false, 3, || {
                    checked.set(checked.get() + 1);
                    checked.get() >= stop_after
                })
                .unwrap();
            assert!(
                hits.is_none(),
                "cancelled scans cannot publish partial hits"
            );
            assert_eq!(checked.get(), stop_after);
        }
        let checked = Cell::new(0);
        assert!(
            index
                .filenames_cancellable("md", || {
                    checked.set(checked.get() + 1);
                    checked.get() == 8
                })
                .is_none()
        );
        assert_eq!(
            checked.get(),
            8,
            "filename scan must stop before all 32 notes"
        );
        let hits = index
            .search_limited_cancellable("中文", false, SortBy::Name, false, 3, || false)
            .unwrap()
            .unwrap();
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].path.to_str(), Some("00.md"));
        assert_eq!(hits[0].line, 1);
        assert_eq!(hits[1].line, 2);
        assert_eq!(hits[1].offset, "中文😀 first\n".len());
        assert_eq!(hits[2].path.to_str(), Some("01.md"));
        assert!(
            index
                .search_limited_cancellable("/[/", false, SortBy::Name, false, 3, || false)
                .is_err()
        );
    }
}
