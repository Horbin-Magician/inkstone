pub(crate) mod assets;
mod model;
mod page;
mod verify;
pub(super) use page::recognize;
use serde::Deserialize;
#[derive(Deserialize)]
pub(super) struct Formula {
    marker: String,
    latex: String,
    page: usize,
    tag: Option<String>,
    image: String,
}

pub(super) fn insert(mut body: String, formulas: &[Formula]) -> String {
    let mut appendix = String::new();
    for f in formulas {
        let tag = f
            .tag
            .as_ref()
            .map(|n| format!("\\tag{{{n}}}"))
            .unwrap_or_default();
        let block = format!(
            "\n\n$$\n{}{tag}\n$$\n\n[原式 · 第 {} 页]({})\n\n",
            f.latex, f.page, f.image
        );
        if body.contains(&f.marker) {
            body = body.replacen(&f.marker, &block, 1).replace(&f.marker, "");
        } else {
            appendix.push_str(&block);
        }
    }
    if !appendix.is_empty() {
        body.push_str("\n\n## 按页提取的公式");
        body.push_str(&appendix);
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_inline_marker_and_keep_unplaced_equation() {
        let formulas: Vec<Formula> = serde_json::from_str(r#"[{"marker":"INK1","latex":"x","page":1,"tag":"1","image":"formula_1.png"},{"marker":"INK2","latex":"y","page":2,"tag":null,"image":"formula_2.png"}]"#).unwrap();
        let body = insert("before INK1 after".into(), &formulas);
        assert!(body.contains("before \n\n$$\nx\\tag{1}\n$$"));
        assert!(body.contains("after\n\n## 按页提取的公式\n\n$$\ny\n$$"));
        assert!(body.contains("[原式 · 第 2 页](formula_2.png)"));
    }
}
