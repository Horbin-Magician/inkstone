use super::*;

struct Client {
    session: ToolHost,
    proposals: Vec<ChangeSet>,
}

fn fixture(
    vault: Vault,
    scope: Scope,
    excluded: Vec<PathBuf>,
    snapshot: Option<(PathBuf, String, Range<usize>)>,
) -> Result<Client> {
    let editor = snapshot.map(|(path, text, range)| EditorSnapshot {
        path,
        text,
        selection: Some(range),
    });
    let view = Snapshot::capture(
        vault,
        scope,
        excluded,
        editor,
        &Index::default(),
        &AtomicBool::new(false),
    )?;
    Ok(Client {
        session: view.session("test".into()),
        proposals: vec![],
    })
}

impl Client {
    fn call(&mut self, name: &str, arguments: Value) -> Result<Value> {
        match self.session.execute(Call::parse(name, arguments)?)? {
            Outcome::Data(value) => Ok(value),
            Outcome::Proposal { changes, .. } => {
                self.proposals.push(changes);
                Ok(Value::Null)
            }
            _ => bail!("expected data or a proposal"),
        }
    }
}
#[test]
fn pdf_tools_prefer_parsed_markdown_and_fall_back_to_the_original() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir(&root).unwrap();
    let vault = Vault::open(&root, dir.path().join("history")).unwrap();
    let pdf = Path::new("paper.PDF");
    std::fs::write(
        root.join(pdf),
        include_bytes!("../../../inkstone-desktop/tests/fixtures/two-pages.pdf"),
    )
    .unwrap();
    std::fs::write(root.join("note.md"), "[paper](paper.PDF)").unwrap();
    let mut host = fixture(vault.clone(), Scope::Vault, vec![], None).unwrap();
    let read = host.call("read_note", json!({"path":pdf})).unwrap();
    assert!(read["text"].as_str().unwrap().contains("INKSTONE notes"));
    assert!(!host.session.sources[0].parsed_pdf);
    assert!(
        !host.call("get_outline", json!({"path":pdf})).unwrap()["headings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        host.call("get_links", json!({"path":pdf})).unwrap()["backlinks"],
        json!(["note.md"])
    );
    assert!(
        host.call(
            "propose_changes",
            json!({"changes":[{"path":pdf,"content":"new"}]})
        )
        .is_err()
    );
    let parsed = parsed_markdown(pdf);
    std::fs::write(root.join(&parsed), "# 解析标题\n[[note]]").unwrap();
    let mut host = fixture(vault, Scope::Vault, vec![], None).unwrap();
    assert_eq!(
        host.call("list_notes", json!({})).unwrap()["paths"],
        json!(["note.md", pdf])
    );
    assert_eq!(
        host.call("read_note", json!({"path":pdf})).unwrap()["text"],
        "# 解析标题\n[[note]]"
    );
    assert!(host.session.sources[0].parsed_pdf);
    assert_eq!(
        host.call("get_links", json!({"path":pdf})).unwrap()["links"],
        json!(["note.md"])
    );
    assert_eq!(
        host.call("search_notes", json!({"query":"解析标题"}))
            .unwrap()["matches"][0]["source"]["path"],
        json!(pdf)
    );
    assert_eq!(
        host.call("search_notes", json!({"query":"INKSTONE notes"}))
            .unwrap()["matches"],
        json!([])
    );
    assert!(host.call("read_note", json!({"path":parsed})).is_err());
}

#[test]
fn parsed_pdf_selection_limits_search_and_citation_ranges() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir(&root).unwrap();
    let vault = Vault::open(&root, dir.path().join("history")).unwrap();
    let pdf = Path::new("paper.pdf");
    std::fs::write(root.join(pdf), b"unused").unwrap();
    let text = "包含未选内容。选区";
    let selected = text.find("选区").unwrap()..text.len();
    let mut host = fixture(
        vault,
        Scope::Notes(vec![pdf.into()]),
        vec![],
        Some((parsed_markdown(pdf), text.into(), selected.clone())),
    )
    .unwrap();
    let read = host.call("read_note", json!({"path":pdf})).unwrap();
    assert_eq!(read["text"], "选区");
    assert_eq!(host.session.sources[0].range, selected);
    assert_eq!(host.session.sources[0].hash, hash(text));
    assert!(host.session.sources[0].parsed_pdf && host.session.sources[0].from_editor);
    assert_eq!(
        host.call("search_notes", json!({"query":"未选内容"}))
            .unwrap()["matches"],
        json!([])
    );
}

#[test]
fn pdf_reader_selection_never_loads_the_attachment_or_its_properties() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir(&root).unwrap();
    let vault = Vault::open(&root, dir.path().join("history")).unwrap();
    let pdf = Path::new("paper.pdf");
    std::fs::write(root.join(pdf), b"unused").unwrap();
    std::fs::write(root.join(parsed_markdown(pdf)), "正文未共享").unwrap();
    std::fs::write(root.join(properties::sidecar(pdf)), "title: private").unwrap();
    let mut host = fixture(
        vault,
        Scope::Notes(vec![pdf.into()]),
        vec![],
        Some((pdf.into(), "划选".into(), 0..6)),
    )
    .unwrap();
    assert_eq!(
        host.call("get_context", json!({})).unwrap()["scope"],
        "selection"
    );
    let read = host.call("read_note", json!({"path":pdf})).unwrap();
    assert_eq!(read["text"], "划选");
    assert_eq!(read["source"]["parsed_pdf"], false);
    assert!(host.session.view.pdf_properties.is_empty());
    assert!(host.call("get_properties", json!({"path":pdf})).is_err());
    assert!(
        host.call(
            "propose_changes",
            json!({"changes":[{"path":pdf,"content":"new"}]})
        )
        .is_err()
    );
}

#[test]
fn oversized_notes_are_skipped_before_decoding_and_cannot_be_proposed_as_new() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir(&root).unwrap();
    let vault = Vault::open(&root, dir.path().join("history")).unwrap();
    let large = Path::new("large.md");
    std::fs::write(root.join(large), [0xff]).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(root.join(large))
        .unwrap()
        .set_len(MAX_NOTE_BYTES as u64 + 1)
        .unwrap();
    std::fs::write(root.join("small.md"), "可读取").unwrap();
    let mut host = fixture(vault.clone(), Scope::Vault, vec![], None).unwrap();
    assert_eq!(
        host.session.view.index.note_paths(),
        [PathBuf::from("small.md")]
    );
    let proposal = json!({"changes":[{"path": large, "content":"new"}]});
    assert!(host.call("propose_changes", proposal).is_err());
    assert!(host.proposals.is_empty());
    std::fs::write(root.join(large), vec![b'a'; MAX_NOTE_BYTES]).unwrap();
    assert_eq!(
        read_indexable_note(&vault, large).unwrap().unwrap().len(),
        MAX_NOTE_BYTES
    );
    std::fs::write(root.join(large), [0xff]).unwrap();
    assert!(read_indexable_note(&vault, large).is_err());
}

#[test]
fn notes_scope_distinguishes_missing_and_empty_files_and_rechecks_creation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir(&root).unwrap();
    let vault = Vault::open(&root, dir.path().join("history")).unwrap();
    vault.create(Path::new("empty.md"), "").unwrap();
    let mut host = fixture(
        vault.clone(),
        Scope::Notes(vec!["new.md".into(), "empty.md".into()]),
        vec![],
        None,
    )
    .unwrap();
    assert!(host.call("read_note", json!({"path":"new.md"})).is_err());
    assert_eq!(
        host.call("read_note", json!({"path":"empty.md"})).unwrap()["text"],
        ""
    );
    host.call(
        "propose_changes",
        json!({"changes":[
            {"path":"new.md","content":"new note"},
            {"path":"empty.md","content":"updated empty note"}
        ]}),
    )
    .unwrap();
    let proposal = &host.proposals[0];
    assert_eq!(proposal.changes[0].before, None);
    assert_eq!(proposal.changes[1].before.as_deref(), Some(""));
    proposal.validate(&vault).unwrap();
    assert_eq!(vault.read(Path::new("new.md")).unwrap(), None);
    vault
        .create(Path::new("new.md"), "external content")
        .unwrap();
    assert!(proposal.validate(&vault).is_err());
    proposal.apply(&vault, || false);
    assert_eq!(
        vault.read(Path::new("new.md")).unwrap().as_deref(),
        Some("external content")
    );
    assert_eq!(
        vault.read(Path::new("empty.md")).unwrap().as_deref(),
        Some("")
    );
}
#[test]
fn notes_scope_new_note_proposal_applies_without_overwriting_other_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir(&root).unwrap();
    let vault = Vault::open(&root, dir.path().join("history")).unwrap();
    let mut host = fixture(
        vault.clone(),
        Scope::Notes(vec!["new.md".into()]),
        vec![],
        None,
    )
    .unwrap();
    assert!(
        host.call(
            "propose_changes",
            json!({"changes":[{"path":"other.md","content":"outside"}]})
        )
        .is_err()
    );
    host.call(
        "propose_changes",
        json!({"changes":[{"path":"new.md","content":"new note"}]}),
    )
    .unwrap();
    host.proposals[0].validate(&vault).unwrap();
    host.proposals[0].apply(&vault, || false);
    assert_eq!(
        vault.read(Path::new("new.md")).unwrap().as_deref(),
        Some("new note")
    );
    assert_eq!(vault.read(Path::new("other.md")).unwrap(), None);
}
#[test]
fn create_note_only_proposes_new_paths_in_scope() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir(&root).unwrap();
    let vault = Vault::open(&root, dir.path().join("history")).unwrap();
    vault.create(Path::new("计划/已有.md"), "").unwrap();
    let mut host = fixture(
        vault.clone(),
        Scope::Folder("计划".into()),
        vec!["计划/私人".into()],
        None,
    )
    .unwrap();
    host.call("read_note", json!({"path":"计划/已有.md"}))
        .unwrap();
    for path in ["计划/已有.md", "其他.md", "计划/私人/a.md", "计划/a.pdf"] {
        assert!(
            host.call("propose_create", json!({"path":path,"content":"正文"}))
                .is_err()
        );
    }
    let path = Path::new("计划/下周.md");
    let args = json!({"path":path,"content":"# 下周"});
    host.call("propose_create", args.clone()).unwrap();

    assert_eq!(host.proposals.len(), 1);
    assert_eq!(host.proposals[0].changes[0].before, None);
    assert_eq!(vault.read(path).unwrap(), None);
    host.proposals[0].apply(&vault, || false);
    assert_eq!(vault.read(path).unwrap().as_deref(), Some("# 下周"));
}
#[test]
fn scope_blocks_escape_and_exclusions() {
    let s = Scope::Folder("work".into());
    for path in [
        "../work/a.md",
        "/work/a.md",
        "work/../a.md",
        "work/private/a.md",
        "work/.secret.md",
        "work/a.txt",
    ] {
        assert!(!s.allows(Path::new(path), &["work/private".into()]));
    }
    assert!(s.allows(Path::new("work/a.md"), &[]));
}
#[test]
fn reads_nested_notes_using_native_directory_entries() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    let folder = PathBuf::from("项目").join("记录");
    let note = folder.join("周报.md");
    std::fs::create_dir_all(root.join(&folder)).unwrap();
    std::fs::write(root.join(&note), "进展").unwrap();
    let vault = Vault::open(&root, dir.path().join("history")).unwrap();
    for scope in [
        Scope::Vault,
        Scope::Folder(folder),
        Scope::Notes(vec![note.clone()]),
    ] {
        let mut host = fixture(vault.clone(), scope, vec![], None).unwrap();
        assert_eq!(
            host.call("read_note", json!({"path": note})).unwrap()["text"],
            "进展"
        );
    }
}

#[test]
fn selection_cannot_read_surroundings_and_proposal_never_writes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir(&root).unwrap();
    let vault = Vault::open(&root, dir.path().join("history")).unwrap();
    vault.create(Path::new("a.md"), "secret中文tail").unwrap();
    let mut host = fixture(
        vault.clone(),
        Scope::Notes(vec!["a.md".into()]),
        vec![],
        Some(("a.md".into(), "secret中文tail".into(), 6..12)),
    )
    .unwrap();
    let read = host.call("read_note", json!({"path":"a.md"})).unwrap();
    let hits = host.call("search_notes", json!({"query":"文"})).unwrap();
    assert_eq!(
        hits["matches"][0]["source"]["range"],
        json!({"start":3,"end":6})
    );
    assert_eq!(read["text"], "中文");
    assert_eq!(read["source"]["range"]["start"], 0);
    host.call(
        "propose_changes",
        json!({"changes":[{"path":"a.md","content":"修改","reason":"test"}]}),
    )
    .unwrap();
    assert_eq!(host.proposals[0].changes[0].after, "secret修改tail");
    assert_eq!(
        vault.read(Path::new("a.md")).unwrap().unwrap(),
        "secret中文tail"
    );
    assert!(host.call("read_note", json!({"path":"../a.md"})).is_err());
}
#[test]
fn replacement_uses_only_unique_text_in_read_selection() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir(&root).unwrap();
    let vault = Vault::open(&root, dir.path().join("history")).unwrap();
    let text = "外甲乙乙丙外";
    vault.create(Path::new("a.md"), text).unwrap();
    let mut host = fixture(
        vault,
        Scope::Notes(vec!["a.md".into()]),
        vec![],
        Some(("a.md".into(), text.into(), 3..15)),
    )
    .unwrap();
    let read = host
        .call("read_note", json!({"path":"a.md","end":9}))
        .unwrap();
    let mut replace = |original: &str| {
        host.call("propose_replacements",json!({"changes":[{"path":"a.md","source":read["source"]["id"],"original":original,"replacement":"新","reason":"test"}]}))
    };
    for invalid in ["外", "丙", "乙", ""] {
        assert!(replace(invalid).is_err());
    }
    replace("甲乙").unwrap();
    assert_eq!(host.proposals[0].changes[0].after, "外新乙丙外");
    assert_eq!(
        host.session
            .view
            .vault
            .read(Path::new("a.md"))
            .unwrap()
            .as_deref(),
        Some(text)
    );
}

#[test]
fn partial_read_cannot_replace_full_note() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir(&root).unwrap();
    let vault = Vault::open(&root, dir.path().join("history")).unwrap();
    vault.create(Path::new("a.md"), &"a".repeat(13000)).unwrap();
    let mut host = fixture(vault, Scope::Vault, vec![], None).unwrap();
    host.call("read_note", json!({"path":"a.md"})).unwrap();
    let proposal = json!({"changes":[{"path":"a.md","content":"new","reason":"test"}]});
    assert!(host.call("propose_changes", proposal.clone()).is_err());
    host.call("read_note", json!({"path":"a.md","start":12000}))
        .unwrap();
    assert!(host.call("propose_changes", proposal).is_ok());
}
#[cfg(unix)]
#[test]
fn symlink_read_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(dir.path().join("outside.md"), "secret").unwrap();
    std::os::unix::fs::symlink(dir.path().join("outside.md"), root.join("alias.md")).unwrap();
    let vault = Vault::open(&root, dir.path().join("history")).unwrap();
    let mut host = fixture(vault, Scope::Vault, vec![], None).unwrap();
    assert!(host.call("read_note", json!({"path":"alias.md"})).is_err());
}

#[test]
fn catalog_and_decoder_disallow_approval_paths_and_malformed_calls() {
    let tools = Call::catalog();
    let names: BTreeSet<_> = tools.iter().map(|t| t.name).collect();
    assert_eq!(names.len(), tools.len());
    for definition in tools {
        assert_eq!(definition.schema["type"], "object");
        assert_eq!(definition.schema["additionalProperties"], false);
    }
    for (name, args) in [
        ("apply_changes", json!({})),
        ("get_context", json!({"vault":"/tmp"})),
        ("read_note", json!({"path":"a.md","start":-1})),
        ("read_note", json!({"path":"a.md","scope":"vault"})),
        (
            "propose_changes",
            json!({"changes":[{"path":"a.md","content":"","before":"fake"}]}),
        ),
    ] {
        assert!(Call::parse(name, args).is_err());
    }
}

#[test]
fn grants_reuse_only_matching_index_entries_and_never_share_receipts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir(&root).unwrap();
    let vault = Vault::open(&root, dir.path().join("history")).unwrap();
    let a = Path::new("a.md");
    vault
        .create(a, "---\ntags: [red, blue]\n---\n# A\nhello [[private]]")
        .unwrap();
    vault
        .create(Path::new("private.md"), "secret [[a]]")
        .unwrap();
    let cache = Index::build(&vault).unwrap();
    let snapshot = Snapshot::capture(
        vault,
        Scope::Vault,
        vec!["private.md".into()],
        None,
        &cache,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(Arc::ptr_eq(&snapshot.index.notes[a], &cache.notes[a]));
    let mut one = Client {
        session: snapshot.session("one".into()),
        proposals: vec![],
    };
    let mut two = Client {
        session: snapshot.session("two".into()),
        proposals: vec![],
    };
    let links = one.call("get_links", json!({"path":a})).unwrap();
    assert_eq!(links, json!({"links":[],"backlinks":[]}));
    assert_eq!(
        one.call("get_properties", json!({"path":a})).unwrap()["properties"][0]["value"],
        json!(["red", "blue"])
    );
    assert_eq!(one.call("list_notes", json!({})).unwrap()["total"], 1);
    assert!(
        one.session
            .execute(Call::parse("open_note", json!({"path":"private.md"})).unwrap())
            .is_err()
    );
    let read = one.call("read_note", json!({"path":a})).unwrap();
    let change = json!({"changes":[{"path":a,"content":"new"}]});
    assert!(two.call("propose_changes", change.clone()).is_err());
    assert!(one.call("propose_changes", change).is_ok());
    let reveal = json!({"source":read["source"]["id"]});
    assert!(matches!(
        one.session
            .execute(Call::parse("reveal_source", reveal.clone()).unwrap()),
        Ok(Outcome::Reveal(_))
    ));
    assert!(
        two.session
            .execute(Call::parse("reveal_source", reveal).unwrap())
            .is_err()
    );
    let hit = one.call("search_notes", json!({"query":"hello"})).unwrap();
    assert!(one.call("propose_replacements",json!({"changes":[{"path":a,"original":"hello","replacement":"","reason":"test","source":hit["matches"][0]["source"]["id"]}]})).is_err());
}

#[test]
fn pdf_properties_are_snapshotted_and_not_shared_with_a_selection() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    std::fs::create_dir(&root).unwrap();
    let vault = Vault::open(&root, dir.path().join("history")).unwrap();
    let path = Path::new("paper.pdf");
    std::fs::write(root.join(path), b"original").unwrap();
    let parsed = parsed_markdown(path);
    std::fs::write(root.join(&parsed), "disk only").unwrap();
    let meta = root.join(properties::sidecar(path));
    std::fs::write(&meta, "---\nauthor: hidden\n---\n").unwrap();
    let mut full = fixture(vault.clone(), Scope::Vault, vec![], None).unwrap();
    std::fs::write(&meta, "---\nauthor: changed\n---\n").unwrap();
    let args = json!({"path":path});
    assert_eq!(
        full.call("get_properties", args.clone()).unwrap()["properties"][0]["value"],
        "hidden"
    );
    let mut selected = fixture(
        vault,
        Scope::Notes(vec![path.into()]),
        vec![],
        Some((parsed, "private quote".into(), 8..13)),
    )
    .unwrap();
    assert_eq!(
        selected.call("get_context", json!({})).unwrap()["scope"],
        "selection"
    );
    assert!(selected.call("get_properties", args.clone()).is_err());
    let read = selected.call("read_note", args).unwrap();
    assert_eq!(read["text"], "quote");
    assert_eq!(read["source"]["range"], json!({"start":0,"end":5}));
    assert!(read["source"].get("hash").is_none());
    assert!(!read.to_string().contains("private"));
}
