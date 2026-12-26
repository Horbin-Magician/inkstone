//! Reproducible synthetic notebook retrieval benchmark; never opens a user's vault.
use inkstone_core::index::Index;
use inkstone_core::vault::Vault;
use inkstone_tools::{Call, Outcome, Scope, Snapshot};
use serde_json::json;
use std::sync::atomic::AtomicBool;
use std::time::Instant;
fn main() -> anyhow::Result<()> {
    let count = std::env::args()
        .nth(1)
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(1000)
        .clamp(1, 10000);
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("notes");
    std::fs::create_dir(&root)?;
    for i in 0..count {
        std::fs::write(
            root.join(format!("note-{i}.md")),
            format!(
                "# 项目 {i}\n\n#知识管理\n\n[[note-{}]]\n\n{}",
                (i + 1) % count,
                "## 研究记录\n\n讨论笔记检索、属性维护和版本恢复。\n\n".repeat(20)
            ),
        )?;
    }
    let vault = Vault::open(&root, dir.path().join("history"))?;
    let start = Instant::now();
    let index = Index::default();
    let cancel = AtomicBool::new(false);
    let view = Snapshot::capture(vault.clone(), Scope::Vault, vec![], None, &index, &cancel)?;
    let mut host = view.session("bench".into());
    let build_ms = start.elapsed().as_millis();
    let start = Instant::now();
    let Outcome::Data(hits) = host.execute(Call::parse(
        "search_notes",
        json!({"query":"版本恢复","limit":20}),
    )?)?
    else {
        unreachable!()
    };
    let search_ms = start.elapsed().as_millis();
    let start = Instant::now();
    let single = Snapshot::capture(
        vault,
        Scope::Notes(vec!["note-0.md".into()]),
        vec![],
        None,
        &index,
        &cancel,
    )?;
    println!(
        "{}",
        json!({"notes":count,"scoped_notes":single.note_count(),"build_ms":build_ms,"search_ms":search_ms,"single_note_ms":start.elapsed().as_millis(),"hits":hits["matches"].as_array().map(Vec::len)})
    );
    Ok(())
}
