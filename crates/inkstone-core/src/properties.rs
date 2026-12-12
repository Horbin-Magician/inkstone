//! Small, source-preserving frontmatter editor. Unknown YAML stays verbatim.
use std::ops::Range;

pub const RATING: &str = "rating";

/// Convert a numeric property to the eleven supported star selections.
pub fn rating_units(value: &str) -> Option<u8> {
    let units = value.trim().parse::<f64>().ok()? * 2.;
    ((0.0..=10.0).contains(&units) && units.fract() == 0.).then_some(units as u8)
}

/// Adjacent metadata for a binary attachment, including trash payloads.
pub fn sidecar(file: &std::path::Path) -> std::path::PathBuf {
    adjacent(file, ".properties.yaml")
}

pub fn annotations(file: &std::path::Path) -> std::path::PathBuf {
    adjacent(file, ".annotations.json")
}

pub fn reading_position(file: &std::path::Path) -> std::path::PathBuf {
    annotations(file).with_extension("position")
}

/// Self-contained Markdown produced by parsing this attachment.
pub fn parsed_markdown(file: &std::path::Path) -> std::path::PathBuf {
    adjacent(file, ".parsed.md")
}

/// Recover the source PDF of a parsed Markdown sidecar, preserving its directory.
pub fn parsed_pdf_source(path: &std::path::Path) -> Option<std::path::PathBuf> {
    let name = path.file_name()?;
    let bytes = name.as_encoded_bytes();
    let source = bytes
        .strip_prefix(b".inkstone-")?
        .strip_suffix(b".parsed.md")?;
    if source.len() <= 4 || !source[source.len() - 4..].eq_ignore_ascii_case(b".pdf") {
        return None;
    }
    // SAFETY: source is a subslice of this OsStr split only beside ASCII markers.
    Some(path.with_file_name(unsafe { std::ffi::OsStr::from_encoded_bytes_unchecked(source) }))
}

/// A user-created note must not inherit a sidecar's reserved filename.
pub fn copy_stem(path: &std::path::Path) -> String {
    let pdf = parsed_pdf_source(path);
    let stem = pdf
        .as_deref()
        .unwrap_or(path)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy();
    let stem = stem
        .trim_start_matches(".inkstone-")
        .trim_start_matches('.');
    let stem = if stem.is_empty() { "未命名" } else { stem };
    if pdf.is_some() {
        format!("{stem}-解析稿")
    } else {
        stem.to_owned()
    }
}

fn adjacent(file: &std::path::Path, suffix: &str) -> std::path::PathBuf {
    let mut name = std::ffi::OsString::from(".inkstone-");
    name.push(file.file_name().unwrap_or_default());
    name.push(suffix);
    file.with_file_name(name)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    #[default]
    Text,
    List,
    Number,
    Checkbox,
    Date,
    DateTime,
    Other,
}
impl Kind {
    pub fn editor_value(self, value: &str) -> String {
        let parsed = serde_json::from_str::<serde_json::Value>(value);
        match (self, parsed) {
            (Self::List, Ok(serde_json::Value::String(text))) => {
                serde_json::to_string(&[text]).unwrap()
            }
            (Self::List, Ok(serde_json::Value::Null)) => "[]".into(),
            (_, Ok(serde_json::Value::String(text))) => text,
            (_, Ok(serde_json::Value::Null)) => String::new(),
            _ => value.to_owned(),
        }
    }
    pub fn infer(value: &str) -> Self {
        match serde_json::from_str::<serde_json::Value>(value) {
            Ok(serde_json::Value::Array(_)) => Self::List,
            Ok(serde_json::Value::Number(_)) => Self::Number,
            Ok(serde_json::Value::Bool(_)) => Self::Checkbox,
            Ok(serde_json::Value::Object(_)) => Self::Other,
            _ => Self::Text,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "文本",
            Self::List => "列表",
            Self::Number => "数字",
            Self::Checkbox => "复选框",
            Self::Date => "日期",
            Self::DateTime => "日期与时间",
            Self::Other => "其他",
        }
    }
    pub fn encode(self, input: &str) -> Result<String, String> {
        use serde_json::Value;
        let trimmed = input.trim();
        match self {
            Self::Text => serde_json::to_string(input).map_err(|e| e.to_string()),
            Self::List => encode_list(input),
            _ if trimmed.is_empty() => Ok("null".into()),
            Self::Number => match serde_json::from_str::<Value>(trimmed) {
                Ok(value @ Value::Number(_)) => Ok(value.to_string()),
                _ => Err("请输入有效数字。".into()),
            },
            Self::Checkbox => match trimmed {
                "true" | "false" => Ok(trimmed.into()),
                _ => Err("复选框值必须是 true 或 false。".into()),
            },
            Self::Date => {
                let date = chrono::NaiveDate::parse_from_str(trimmed, "%Y-%m-%d")
                    .map_err(|_| "请使用 YYYY-MM-DD 日期格式。")?;
                if date.format("%Y-%m-%d").to_string() != trimmed {
                    return Err("请使用 YYYY-MM-DD 日期格式。".into());
                }
                Ok(serde_json::to_string(trimmed).unwrap())
            }
            Self::DateTime => {
                if chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%dT%H:%M").is_err()
                    && chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%dT%H:%M:%S").is_err()
                {
                    return Err("请使用 YYYY-MM-DDTHH:mm 日期时间格式。".into());
                }
                Ok(serde_json::to_string(trimmed).unwrap())
            }
            Self::Other => serde_json::from_str::<Value>(input)
                .map(|v| v.to_string())
                .map_err(|_| "复杂属性请使用有效 JSON 或在源码中编辑。".into()),
        }
    }
}

fn encode_list(input: &str) -> Result<String, String> {
    let input = input.trim();
    let yaml = if input.starts_with('[') || input.starts_with("- ") {
        input.to_owned()
    } else {
        format!("[{input}]")
    };
    let parsed: serde_json::Value = serde_saphyr::from_str(&yaml)
        .map_err(|_| "列表格式无效；包含逗号、冒号等字符的项目请用引号包围。".to_string())?;
    let items = parsed.as_array().ok_or("请使用文本列表。")?;
    let values = items
        .iter()
        .map(|item| {
            item.as_str()
                .ok_or("列表项必须是文本；数字等内容请用引号包围。")
        })
        .collect::<Result<Vec<_>, _>>()?;
    serde_json::to_string(&values).map_err(|e| e.to_string())
}

/// Read note aliases from YAML, preserving commas, quoting and escapes in list items.
pub fn aliases(yaml: &str) -> Vec<String> {
    use serde_json::Value;
    let Ok(Value::Object(values)) = serde_saphyr::from_str::<Value>(yaml) else {
        return vec![];
    };
    let find = |key: &str| {
        values.get(key).or_else(|| {
            values
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(key))
                .map(|(_, value)| value)
        })
    };
    let items = match find("aliases").or_else(|| find("alias")) {
        Some(value @ Value::String(_)) => std::slice::from_ref(value),
        Some(Value::Array(items)) => items.as_slice(),
        _ => return vec![],
    };
    let mut aliases = vec![];
    for value in items.iter().filter_map(Value::as_str) {
        let value = value.trim();
        if !value.is_empty()
            && !value.contains(['\n', '\r'])
            && !aliases.iter().any(|alias: &String| alias == value)
        {
            aliases.push(value.to_owned());
        }
    }
    aliases
}

#[derive(Clone, Debug)]
pub struct Property {
    pub name: String,
    pub value: String,
    pub range: Range<usize>,
}
pub fn block(source: &str) -> Option<Range<usize>> {
    let first = source.split_inclusive('\n').next()?;
    if first.trim_end_matches(['\r', '\n']) != "---" {
        return None;
    }
    let mut offset = first.len();
    for line in source[offset..].split_inclusive('\n') {
        if matches!(line.trim_end_matches(['\r', '\n']), "---" | "...") {
            return Some(0..offset + line.len());
        }
        offset += line.len();
    }
    None
}
pub fn parse(source: &str) -> Vec<Property> {
    let Some(block) = block(source) else {
        return vec![];
    };
    let first = source.split_inclusive('\n').next().unwrap().len();
    let mut offset = first;
    let mut properties: Vec<Property> = vec![];
    for line in source[first..block.end].split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if matches!(trimmed, "---" | "...") {
            break;
        }
        if !line.starts_with([' ', '\t', '#'])
            && let Some((name, value)) = trimmed.split_once(':')
        {
            properties.push(Property {
                name: name.trim().to_string(),
                value: value.trim().to_string(),
                range: offset..offset + line.len(),
            });
        } else if line.starts_with([' ', '\t', '-'])
            && let Some(previous) = properties.last_mut()
        {
            previous.range.end = offset + line.len();
        }
        offset += line.len();
    }
    for property in &mut properties {
        if let Ok(serde_json::Value::Object(values)) =
            serde_saphyr::from_str::<serde_json::Value>(&source[property.range.clone()])
            && let Some(value) = values.get(&property.name)
        {
            property.value = value.to_string();
        }
    }
    properties
}
pub fn set(source: &str, key: &str, value: &str) -> Result<String, String> {
    if key.is_empty()
        || !key
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
    {
        return Err("属性名只能包含文字、数字、下划线或连字符".into());
    }
    let value = if key == RATING {
        let units = rating_units(value).ok_or("评级必须为 0 到 5 星，支持半星。")?;
        (f32::from(units) / 2.).to_string()
    } else if key == "aliases" {
        encode_list(value)?
    } else {
        match serde_json::from_str::<serde_json::Value>(value) {
            Ok(parsed) => parsed.to_string(),
            _ => serde_json::to_string(value).map_err(|e| e.to_string())?,
        }
    };
    let eol = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let line = format!("{key}: {value}{eol}");
    let mut result = source.to_string();
    if let Some(property) = parse(source).into_iter().find(|p| p.name == key) {
        result.replace_range(property.range, &line);
    } else if block(source).is_some() {
        let first = source.find('\n').unwrap() + 1;
        result.insert_str(first, &line);
    } else {
        result = format!("---{eol}{line}---{eol}{source}");
    }
    Ok(result)
}

fn header_value(source: &str) -> Result<serde_json::Value, String> {
    let block = block(source).ok_or("属性已不存在，请重新打开属性编辑。")?;
    let first = source.find('\n').unwrap() + 1;
    let close = source[..block.end]
        .trim_end_matches(['\r', '\n'])
        .rfind('\n')
        .unwrap()
        + 1;
    serde_saphyr::from_str(&source[first..close])
        .map_err(|_| "属性 YAML 无效，请先在源码中修正。".into())
}
fn checked_property(source: &str, key: &str) -> Result<Property, String> {
    let values = header_value(source)?;
    if !values.as_object().is_some_and(|map| map.contains_key(key)) {
        return Err("属性不存在或使用了暂不支持的复杂键。".into());
    }
    parse(source)
        .into_iter()
        .find(|p| p.name == key)
        .ok_or_else(|| "属性位置无法识别。".into())
}
fn validate_header(source: &str) -> Result<(), String> {
    if block(source).is_some() {
        header_value(source).map_err(|_| "修改会破坏 YAML 引用，请先在源码中处理。")?;
    }
    Ok(())
}
pub fn edit(
    source: &str,
    original: Option<&str>,
    key: &str,
    value: &str,
) -> Result<String, String> {
    let Some(original) = original else {
        if block(source).is_some()
            && header_value(source)?
                .as_object()
                .is_some_and(|map| map.contains_key(key))
        {
            return Err("同名属性已存在，请编辑已有属性。".into());
        }
        let result = set(source, key, value)?;
        validate_header(&result)?;
        return Ok(result);
    };
    let property = checked_property(source, original)?;
    if original != key
        && header_value(source)?
            .as_object()
            .is_some_and(|map| map.contains_key(key))
    {
        return Err("同名属性已存在，请使用其他名称。".into());
    }
    let rendered = set("", key, value)?;
    let line = parse(&rendered).into_iter().next().ok_or("属性值无效。")?;
    let mut replacement = rendered[line.range].to_owned();
    if source.contains("\r\n") {
        replacement = replacement.replace('\n', "\r\n");
    }
    let mut result = source.to_owned();
    result.replace_range(property.range, &replacement);
    validate_header(&result)?;
    Ok(result)
}
pub fn remove(source: &str, key: &str) -> Result<String, String> {
    let property = checked_property(source, key)?;
    let mut result = source.to_owned();
    result.replace_range(property.range, "");
    validate_header(&result)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn list_encoding_preserves_items_and_rejects_non_text_values() {
        for (input, expected) in [
            ("", "[]"),
            ("one, two", "[\"one\",\"two\"]"),
            ("- 'Smith, John'\n- 中文", "[\"Smith, John\",\"中文\"]"),
            (
                "['true', '42', '名称: 冒号']",
                "[\"true\",\"42\",\"名称: 冒号\"]",
            ),
        ] {
            assert_eq!(Kind::List.encode(input).unwrap(), expected);
            assert_eq!(
                parse(&set("", "aliases", input).unwrap())[0].value,
                expected
            );
        }
        for input in ["[broken", "[true]", "[42]", "[{nested: value}]"] {
            assert!(Kind::List.encode(input).is_err(), "{input}");
        }
    }
    #[test]
    fn scalar_list_values_remain_single_items_in_the_editor() {
        assert_eq!(
            Kind::List.editor_value("\"Smith, John\""),
            "[\"Smith, John\"]"
        );
        assert_eq!(Kind::List.editor_value("null"), "[]");
        assert_eq!(Kind::Text.editor_value("\"Smith, John\""), "Smith, John");
        assert_eq!(
            Kind::List.editor_value("[\"one\",\"two\"]"),
            "[\"one\",\"two\"]"
        );
    }
    #[test]
    fn explicit_property_types_preserve_text_and_validate_values() {
        assert_eq!(Kind::infer("\"123\""), Kind::Text);
        assert_eq!(Kind::Text.encode("123").unwrap(), "\"123\"");
        assert_eq!(Kind::Text.encode("true").unwrap(), "\"true\"");
        assert_eq!(Kind::Number.encode("12.5").unwrap(), "12.5");
        assert!(Kind::Number.encode("NaN").is_err());
        assert!(Kind::Checkbox.encode("yes").is_err());
        assert_eq!(Kind::Checkbox.encode("false").unwrap(), "false");
        assert!(Kind::Date.encode("2025-02-29").is_err());
        assert!(Kind::Date.encode("2024-2-29").is_err());
        assert_eq!(Kind::Date.encode("2024-02-29").unwrap(), "\"2024-02-29\"");
        assert!(Kind::DateTime.encode("2026-09-29T25:30").is_err());
        assert!(Kind::DateTime.encode("2026-09-29T12:30").is_ok());
    }
    #[test]
    fn adding_properties_rejects_invalid_combination_with_existing_yaml() {
        for header in ["{title: old}", "- one\n- two", "scalar"] {
            let source = format!("---\n{header}\n---\n正文😀");
            assert!(edit(&source, None, "new", "value").is_err(), "{header}");
        }
        let source = "---\r\n# keep\r\ntitle: old\r\n---\r\n正文😀";
        let result = edit(source, None, "new", "value").unwrap();
        assert_eq!(
            result,
            "---\r\nnew: \"value\"\r\n# keep\r\ntitle: old\r\n---\r\n正文😀"
        );
        assert_eq!(header_value(&result).unwrap()["title"], "old");
    }
    #[test]
    fn rename_and_remove_properties_preserve_neighbors_and_reject_collisions() {
        let source = "---\r\n# keep\r\nold: [one, two]\r\nother: value\r\n---\r\n正文😀";
        let renamed = edit(source, Some("old"), "new", "[\"one\",\"two\"]").unwrap();
        assert!(!renamed.contains("old:"));
        assert!(renamed.contains("# keep\r\nnew: [\"one\",\"two\"]\r\nother: value\r\n"));
        assert!(edit(source, Some("old"), "other", "x").is_err());
        assert!(edit(source, Some("missing"), "new", "x").is_err());
        let removed = remove(source, "old").unwrap();
        assert_eq!(removed, "---\r\n# keep\r\nother: value\r\n---\r\n正文😀");
        assert!(remove("---\nanchor: &a value\nref: *a\n---\n", "anchor").is_err());
    }
    #[test]
    fn list_properties_roundtrip_through_editor_without_splitting_items() {
        let source = "---\r\naliases:\r\n  - 'Smith, John'\r\n  - 'It''s a note'\r\n  - 名称\r\nother: '原文' # keep\r\n---\r\n正文😀";
        let property = parse(source)
            .into_iter()
            .find(|p| p.name == "aliases")
            .unwrap();
        let updated = set(source, "aliases", &property.value).unwrap();
        assert_eq!(
            crate::index::parse(&updated).aliases,
            ["Smith, John", "It's a note", "名称"]
        );
        assert!(updated.contains("other: '原文' # keep\r\n"));
        assert!(updated.ends_with("正文😀"));
        assert_eq!(
            parse("---\ntitle: 'It''s a note'\n---\n")[0].value,
            "\"It's a note\""
        );
        assert_eq!(
            crate::index::parse(&set("正文", "aliases", "'Smith, John', \"名称: 冒号\"").unwrap())
                .aliases,
            ["Smith, John", "名称: 冒号"]
        );
        assert!(set(source, "aliases", "[broken").is_err());
        assert!(set(source, "aliases", "[true, 42]").is_err());
        assert!(
            crate::index::parse(&set(source, "aliases", "").unwrap())
                .aliases
                .is_empty()
        );
    }
    #[test]
    fn reserved_metadata_uses_yaml_values_without_splitting_aliases() {
        assert_eq!(
            aliases(
                "aliases: [\"Smith, John\", 'It''s a note', \"\\u4e2d文\", '#名称', 'Smith, John']"
            ),
            ["Smith, John", "It's a note", "中文", "#名称"]
        );
        assert_eq!(
            aliases("aliases:\n  - '名称: 带冒号' # comment\n  - \"引号\\\"测试\""),
            ["名称: 带冒号", "引号\"测试"]
        );
        assert_eq!(aliases("alias: 单个别名"), ["单个别名"]);
        assert!(aliases("aliases: []\nalias: ignored").is_empty());
        assert!(aliases("aliases: [broken").is_empty());
    }
    #[test]
    fn property_changes_preserve_body_and_unrelated_yaml() {
        let source = "---\r\ntitle: old\r\nunknown:\r\n  nested: yes\r\n---\r\n# 原文😀\r\n";
        let result = set(source, "title", "新标题").unwrap();
        assert!(result.contains("unknown:\r\n  nested: yes\r\n"));
        assert!(result.ends_with("# 原文😀\r\n"));
        assert!(result.contains("title: \"新标题\"\r\n"));
        let result = set(&result, "aliases", "工作, 中文").unwrap();
        assert!(result.contains("aliases: [\"工作\",\"中文\"]\r\n"));
        assert!(set(source, "bad\nkey", "x").is_err());
    }
}
