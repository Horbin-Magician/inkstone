//! Repair inline math whose simple-font glyphs were extracted as control characters.
use lopdf::{Document, Object};
use pdfium_render::prelude::*;
use regex::Regex;
use std::{collections::HashMap, path::Path};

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

fn font_map(doc: &Document, id: lopdf::ObjectId) -> HashMap<String, Option<Encoding>> {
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

struct Run {
    text: String,
    raw: String,
    x: f32,
    y: f32,
    size: f32,
}

impl Run {
    fn symbol(&self) -> Option<char> {
        let mut chars = self.text.chars();
        let ch = chars.next()?;
        (chars.next().is_none()
            && (ch.is_ascii_alphanumeric()
                || ('Α'..='ω').contains(&ch)
                || "=+−-()/′<>≤≥≠≈×÷±∝∞∂∇".contains(ch)))
        .then_some(ch)
    }
}

fn latex(ch: char) -> String {
    match ch {
        'Γ' => r"\Gamma",
        'Δ' => r"\Delta",
        'α' => r"\alpha",
        'β' => r"\beta",
        'σ' => r"\sigma",
        'θ' => r"\theta",
        'ρ' => r"\rho",
        'μ' => r"\mu",
        'ξ' => r"\xi",
        'λ' => r"\lambda",
        'π' => r"\pi",
        'Ω' => r"\Omega",
        '≤' => r"\leq",
        '≥' => r"\geq",
        '≠' => r"\neq",
        '≈' => r"\approx",
        '×' => r"\times",
        '÷' => r"\div",
        '±' => r"\pm",
        '∝' => r"\propto",
        '∞' => r"\infty",
        '∂' => r"\partial",
        '∇' => r"\nabla",
        '−' => "-",
        '′' => "'",
        _ => return ch.to_string(),
    }
    .into()
}

struct Expression {
    math: String,
    baseline: String,
    raised: String,
}

// Only linear notation is supported. Larger delimiters can have a shifted
// text origin even though they enclose the baseline expression.
fn expression(runs: &[Run], left: &Run, right: &Run) -> Option<Expression> {
    let isolated_greek =
        runs.len() == 1 && runs[0].symbol().is_some_and(|c| ('Α'..='ω').contains(&c));
    if !(isolated_greek || runs.iter().any(|r| r.raw != r.text))
        || left.symbol().is_some()
        || !left.text.chars().any(char::is_alphabetic)
        || !right.text.chars().any(char::is_alphabetic)
        || (left.y - right.y).abs() > left.size * 0.2
    {
        return None;
    }
    let mut previous = left.x;
    let mut result = Expression {
        math: String::new(),
        baseline: String::new(),
        raised: String::new(),
    };
    let mut depth = 0;
    let mut previous_script = false;
    for r in runs {
        let ch = r.symbol()?;
        if r.x <= previous
            || r.x >= right.x
            || (r.y - left.y).abs() > left.size
            || r.size < left.size * 0.45
        {
            return None;
        }
        previous = r.x;
        let offset = r.y - left.y;
        let small = r.size < left.size * 0.91;
        let superscript = small && offset > left.size * 0.13;
        let subscript = small && offset < -left.size * 0.10;
        // Adjacent reduced glyphs may be a multi-character or nested script.
        // Leave those to the extractor until their grouping is known.
        if (superscript || subscript) && (previous_script || result.math.is_empty()) {
            return None;
        }
        previous_script = superscript || subscript;
        let token = latex(ch);
        if superscript {
            result.raised.push(ch);
            if ch == '′' {
                result.math.push('\'');
            } else {
                result.math.push_str(&format!("^{{{token}}}"));
            }
        } else {
            if !r.raw.chars().any(char::is_control) {
                result.baseline.push(ch);
            }
            if subscript {
                result.math.push_str(&format!("_{{{token}}}"));
            } else {
                if !matches!(ch, '(' | ')') && offset.abs() > left.size * 0.23 {
                    return None;
                }
                if ch == '(' {
                    depth += 1;
                } else if ch == ')' {
                    depth -= 1;
                    if depth < 0 {
                        return None;
                    }
                }
                if token.starts_with(|c: char| c.is_ascii_alphabetic())
                    && result.math.rsplit_once('\\').is_some_and(|(_, s)| {
                        !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphabetic())
                    })
                {
                    result.math.push(' ');
                }
                result.math.push_str(&token);
            }
        }
    }
    (depth == 0).then_some(result)
}

fn anchor(s: &str) -> String {
    s.split_whitespace()
        .map(regex::escape)
        .collect::<Vec<_>>()
        .join(r"[^\S\r\n]*")
}

fn insert(body: &mut String, left: &str, right: &str, expr: Expression) {
    if left.len() + right.len() < 12 || left.is_empty() || right.is_empty() {
        return;
    }
    let pattern = format!("({})([^\r\n]{{0,160}}?)({})", anchor(left), anchor(right));
    let Ok(re) = Regex::new(&pattern) else {
        return;
    };
    let mut matches = re.captures_iter(body).filter(|m| {
        let plain: String = m[2]
            .chars()
            .filter(|c| !c.is_whitespace() && !"*~$".contains(*c))
            .collect();
        if plain != expr.baseline {
            return false;
        }
        let matched = m.get(0).unwrap();
        if left.starts_with(char::is_alphanumeric)
            && body[..matched.start()].ends_with(char::is_alphanumeric)
        {
            return false;
        }
        if right.ends_with(char::is_alphabetic)
            && body[matched.end()..].starts_with(|c: char| c.is_ascii_alphabetic())
        {
            return false;
        }
        // When a Greek symbol was already readable, repair it only if it ran into prose.
        if expr.baseline.chars().count() == 1
            && expr.baseline.chars().all(|c| ('Α'..='ω').contains(&c))
        {
            return m[2].starts_with(&expr.baseline) && left.ends_with(char::is_alphabetic)
                || m[2].ends_with(&expr.baseline) && right.starts_with(char::is_alphabetic);
        }
        true
    });
    let Some(m) = matches.next() else {
        return;
    };
    if matches.next().is_some() {
        return;
    }
    let whole = m.get(0).unwrap();
    let start = whole.start();
    let end = whole.end();
    let mut replace_from = start;
    // Remove a detached math block only when all of its glyphs were recovered
    // as superscripts in this exact source expression.
    if !expr.raised.is_empty()
        && let Some(prefix) = body[..start].trim_end().strip_suffix("$$")
        && let Some((before, tail)) = prefix.rsplit_once("$$")
        && tail.split_whitespace().collect::<String>() == expr.raised
        && (before.is_empty() || before.ends_with("\n\n"))
    {
        replace_from = before.len();
    }
    let gap = if right.starts_with(['.', ',', ';', ':', ')']) {
        ""
    } else {
        " "
    };
    let repaired = format!("{} ${}${gap}{}", &m[1], expr.math, &m[3]);
    body.replace_range(replace_from..end, &repaired);
}

fn repair(
    body: &str,
    page: &PdfPage,
    text: &PdfPageText,
    fonts: &HashMap<String, Option<Encoding>>,
) -> String {
    let mut out = body.to_owned();
    let mut runs = Vec::new();
    for obj in page.objects().iter() {
        let Some(t) = obj.as_text_object() else {
            runs.clear();
            continue;
        };
        let raw = text.for_object(t);
        let raw = raw.trim_matches([' ', '\r', '\n']);
        if raw.is_empty() {
            continue;
        }
        let mut decoded = raw.to_owned();
        if raw.chars().any(char::is_control)
            && let Some(Some(map)) = fonts.get(&t.font().name())
        {
            decoded = raw
                .chars()
                .map(|c| {
                    if c.is_control() {
                        map.get(&(c as u8)).copied().unwrap_or(c)
                    } else {
                        c
                    }
                })
                .collect();
        }
        let run = Run {
            text: decoded,
            raw: raw.into(),
            x: t.get_horizontal_translation().value,
            y: t.get_vertical_translation().value,
            size: t.scaled_font_size().value,
        };
        if run.symbol().is_none() {
            if let Some((left, symbols)) = runs.split_first()
                && !symbols.is_empty()
                && let Some(expr) = expression(symbols, left, &run)
            {
                insert(&mut out, &left.text, &run.text, expr);
            }
            runs.clear();
        }
        runs.push(run);
    }
    out
}

pub(super) fn restore(
    markdown: &str,
    source: &Path,
    pdf: &PdfDocument,
    check: impl Fn() -> anyhow::Result<()>,
) -> anyhow::Result<String> {
    let mut fonts = None;
    let mut output = String::new();
    let mut end = 0;
    let mut pages = crate::paper::MARKER.captures_iter(markdown).peekable();
    while let Some(m) = pages.next() {
        check()?;
        let start = m.get(0).unwrap().end();
        output.push_str(&markdown[end..start]);
        end = pages
            .peek()
            .map_or(markdown.len(), |m| m.get(0).unwrap().start());
        let body = &markdown[start..end];
        if let Ok(n) = m[1].parse::<i32>()
            && n > 0
            && let Ok(page) = pdf.pages().get(n - 1)
            && let Ok(text) = page.text()
            && text
                .all()
                .chars()
                .any(|c| c.is_ascii_control() && !c.is_whitespace())
            && let Some((doc, ids)) = fonts.get_or_insert_with(|| {
                Document::load(source).ok().map(|d| {
                    let ids = d.get_pages();
                    (d, ids)
                })
            })
            && let Some(id) = ids.get(&(n as u32))
        {
            output.push_str(&repair(body, &page, &text, &font_map(doc, *id)));
        } else {
            output.push_str(body);
        }
    }
    output.push_str(&markdown[end..]);
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::dictionary;

    fn run(raw: &str, text: &str, x: f32, y: f32, size: f32) -> Run {
        Run {
            raw: raw.into(),
            text: text.into(),
            x,
            y,
            size,
        }
    }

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

    #[test]
    fn rebuilds_the_expression_from_glyph_positions_and_removes_its_detached_block() {
        let left = run("Thus", "Thus", 0., 10., 10.);
        let right = run(". The fitted values", ". The fitted values", 85., 10., 10.);
        let symbols = [
            run("θ", "θ", 20., 10., 10.),
            run("i", "i", 25., 8., 7.),
            run("\x03", "=", 30., 10., 10.),
            run("ρ", "ρ", 35., 10., 10.),
            run("\x06", "(", 40., 17., 10.),
            run("x", "x", 45., 10., 10.),
            run("−", "−", 50., 10., 10.),
            run("x", "x", 55., 10., 10.),
            run("\x05", "′", 60., 14., 7.),
            run("\x07", ")", 65., 17., 10.),
            run("α", "α", 70., 15., 7.),
        ];
        let expr = expression(&symbols, &left, &right).unwrap();
        let mut body =
            "$$\n′ α\n$$\n\nThusθ~*i*~ ρ *x* − *x* . The fitted values follow.".to_owned();
        insert(&mut body, &left.text, &right.text, expr);
        assert_eq!(
            body,
            r"Thus $\theta_{i}=\rho(x-x')^{\alpha}$. The fitted values follow."
        );
    }

    #[test]
    fn restores_a_missing_glyph_only_at_an_unambiguous_anchor() {
        let left = run("Here", "Here", 0., 10., 10.);
        let right = run("denotes a function", "denotes a function", 35., 10., 10.);
        let symbol = run("\x07", "Γ", 25., 10., 10.);
        let fix = |body: &mut String| {
            insert(
                body,
                &left.text,
                &right.text,
                expression(std::slice::from_ref(&symbol), &left, &right).unwrap(),
            )
        };
        let mut body = "Here denotes a function.".to_string();
        fix(&mut body);
        assert_eq!(body, r"Here $\Gamma$ denotes a function.");
        fix(&mut body);
        assert_eq!(body, r"Here $\Gamma$ denotes a function.");
        for original in [
            "Here denotes a function. Here denotes a function.",
            "Here x denotes a function.",
        ] {
            let mut body = original.to_owned();
            fix(&mut body);
            assert_eq!(body, original);
        }
    }
}
