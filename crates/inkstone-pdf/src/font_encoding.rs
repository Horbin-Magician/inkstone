//! Resolve legacy single-byte symbol codes using each page's own font resources.
use lopdf::{Document, Object};
use std::{
    cell::OnceCell,
    collections::{BTreeMap, HashMap},
    path::Path,
};

pub(super) struct FontEncodings<'a> {
    source: &'a Path,
    document: OnceCell<Option<(Document, BTreeMap<u32, lopdf::ObjectId>)>>,
}

impl<'a> FontEncodings<'a> {
    pub fn new(source: &'a Path) -> Self {
        Self {
            source,
            document: OnceCell::new(),
        }
    }
    pub fn page(&self, number: u32) -> PageFonts {
        let parsed = self.document.get_or_init(|| {
            let doc = Document::load(self.source).ok()?;
            let ids = doc.get_pages();
            Some((doc, ids))
        });
        parsed
            .as_ref()
            .and_then(|(doc, ids)| ids.get(&number).map(|id| font_map(doc, *id)))
            .unwrap_or_default()
    }
}
type Encoding = HashMap<u8, char>;

// These are PostScript glyph names in the font's /Encoding /Differences,
// not fixed character codes. The same byte can mean different things in two fonts.
fn glyph(name: &[u8]) -> Option<char> {
    let name = std::str::from_utf8(name).ok()?.split('.').next()?;
    // Math fonts also use named optical-size variants outside the Adobe Glyph List.
    let canonical = match name {
        "Gamma1" => "Gamma",
        "Delta1" => "Deltagreek",
        "equal1" => "equal",
        "prime" => "minute",
        "parenleftbig" | "parenleftBig" | "parenleftbigg" | "parenleftBigg" => "parenleft",
        "parenrightbig" | "parenrightBig" | "parenrightbigg" | "parenrightBigg" => "parenright",
        _ => name,
    };
    if let Some(mapped) = pdf_encoding::glyphname_to_unicode(canonical) {
        let mut chars = mapped.chars();
        let ch = chars.next()?;
        return chars.next().is_none().then_some(ch);
    }
    // Adobe production names can encode a single Unicode scalar directly.
    let hex = name
        .strip_prefix("uni")
        .filter(|s| s.len() == 4)
        .or_else(|| {
            name.strip_prefix('u')
                .filter(|s| (4..=6).contains(&s.len()))
        })?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    char::from_u32(u32::from_str_radix(hex, 16).ok()?)
}

fn encoding(doc: &Document, font: &lopdf::Dictionary) -> Encoding {
    let mut result = Encoding::new();
    if let Ok(diffs) = font
        .get_deref(b"Encoding", doc)
        .and_then(Object::as_dict)
        .and_then(|d| d.get_deref(b"Differences", doc))
        .and_then(Object::as_array)
    {
        let mut code = None;
        for value in diffs {
            match value {
                Object::Integer(n) => code = u8::try_from(*n).ok(),
                Object::Name(name) => {
                    if let Some(n) = code
                        && let Some(ch) = glyph(name)
                    {
                        result.insert(n, ch);
                    }
                    code = code.and_then(|n| n.checked_add(1));
                }
                _ => code = None,
            }
        }
    }
    result
}

pub(super) type PageFonts = HashMap<String, Option<Encoding>>;

fn font_map(doc: &Document, id: lopdf::ObjectId) -> PageFonts {
    let mut fonts = HashMap::new();
    for font in doc.get_page_fonts(id).into_iter().flatten().map(|(_, f)| f) {
        let Ok(name) = font.get(b"BaseFont").and_then(Object::as_name) else {
            continue;
        };
        let Ok(name) = std::str::from_utf8(name) else {
            continue;
        };
        let short = name
            .split_once('+')
            .filter(|(tag, _)| tag.len() == 6 && tag.bytes().all(|c| c.is_ascii_uppercase()))
            .map_or(name, |(_, n)| n);
        let codes = encoding(doc, font);
        // PDFium can report the base name without its subset prefix.
        for key in [name, short] {
            fonts
                .entry(key.to_owned())
                .and_modify(|old: &mut Option<Encoding>| {
                    if old.as_ref() != Some(&codes) {
                        *old = None;
                    }
                })
                .or_insert_with(|| Some(codes.clone()));
        }
    }
    fonts
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::dictionary;
    #[test]
    fn reads_standard_and_unicode_glyph_names_without_guessing_unknown_codes() {
        for (name, ch) in [
            ("lambda", 'λ'),
            ("prime", '′'),
            ("lessequal", '≤'),
            ("uni03C0.alt", 'π'),
            ("u1D465", '𝑥'),
            ("Gamma1", 'Γ'),
        ] {
            assert_eq!(glyph(name.as_bytes()), Some(ch));
        }
        for name in ["customGlyph", "uniD800", "uni00660069", "u+123"] {
            assert_eq!(glyph(name.as_bytes()), None);
        }
    }

    #[test]
    fn resolves_codes_from_each_fonts_differences() {
        let mut doc = Document::new();
        let enc = doc.add_object(dictionary! {
            "Differences" => vec![Object::Integer(17), Object::Name(b"Gamma1".to_vec()), Object::Name(b"unknown".to_vec()), Object::Name(b"equal1".to_vec())]
        });
        let first = encoding(&doc, &dictionary! { "Encoding" => enc });
        let other = encoding(
            &doc,
            &dictionary! { "Encoding" => dictionary! {
                "Differences" => vec![Object::Integer(17), Object::Name(b"parenrightbig".to_vec())]
            }},
        );
        assert_eq!(first, HashMap::from([(17, 'Γ'), (19, '=')]));
        assert_eq!(other.get(&17), Some(&')'));
    }
}
