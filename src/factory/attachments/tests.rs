use super::*;
use crate::factory::{
    FactoryStore,
    intent::Capability,
    orchestrator::{FactoryRun, build_capability_prompt},
};

pub(super) fn temp() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pui-factory-files-test-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&dir).unwrap();
    dir
}
fn intent(dir: &Path) -> Intent {
    Intent::new(
        "Attachment fixture",
        "Read the brief",
        dir.join("repo"),
        "feature-delivery",
        1,
    )
}

#[test]
fn selected_files_are_task_owned_and_exact_after_reopen_copy_and_source_deletion() {
    let dir = temp();
    let original = dir.join("HLD-review.docx");
    let binary = b"PK\0fixture-private-office-body\xff";
    fs::write(&original, binary).unwrap();
    let mut task = intent(&dir);
    fs::create_dir(&task.repo).unwrap();
    fs::create_dir(dir.join("store")).unwrap();
    let store_dir = dir.join("store");
    add_selected(&mut task.attachments, &original).unwrap();
    assert_eq!(task.attachments[0].role, Role::Hld);
    task.attachments[0].role = Role::Reference;
    let beginning = format!("{}é", "a".repeat(WORKER - 1));
    let text = format!("{beginning}{}TAIL-PRIVATE", "b".repeat(PREVIEW));
    add_bytes(&mut task.attachments, "PRD.md", text.as_bytes().into()).unwrap();
    let source_id = task.id.clone();
    save_originals(Some(&store_dir), &mut task).unwrap();
    let mut store = FactoryStore::default();
    store.insert_new_intent(task);
    store.save_to(&store_dir).unwrap();
    fs::remove_file(original).unwrap();
    let reopened = FactoryStore::load_from(&store_dir).unwrap();
    let saved = &reopened.intents[0];
    assert!(saved.attachments.iter().all(|f| f.original.is_none()));
    assert_eq!(saved.attachments[0].role, Role::Reference);
    let restored = for_follow_up(Some(&store_dir), saved).unwrap();
    assert_eq!(restored[1].worker_text().unwrap().len(), WORKER - 1);
    assert_eq!(restored[1].preview().unwrap(), &text[..PREVIEW]);
    let dest = dir.join("export.docx");
    export(&restored[0], &dest).unwrap();
    assert_eq!(fs::read(&dest).unwrap(), binary);
    assert!(export(&restored[1], &dest).is_err());
    assert_eq!(fs::read(&dest).unwrap(), binary);
    let state = fs::read_to_string(store_dir.join("state.json")).unwrap();
    assert!(!state.contains("private-office-body") && !state.contains("TAIL-PRIVATE"));
    let run = FactoryRun::from_intent(saved, store.blueprint("feature-delivery").unwrap(), 2);
    let prompt = build_capability_prompt(saved, &run, Capability::Build, "");
    assert!(prompt.contains("HLD-review.docx") && prompt.contains("\"utf8_prefix\":null"));
    assert!(prompt.contains("\"worker_text_bytes\":4095"));
    assert!(
        !prompt.contains("private-office-body")
            && !prompt.contains("TAIL-PRIVATE")
            && !prompt.contains(dir.to_str().unwrap())
    );
    let mut follow_up = intent(&dir);
    follow_up.attachments = restored;
    follow_up.attachments[1].role = Role::Lld;
    save_originals(Some(&store_dir), &mut follow_up).unwrap();
    assert_eq!(saved.attachments[1].role, Role::Prd);
    remove_originals(&store_dir, &source_id).unwrap();
    assert!(for_follow_up(Some(&store_dir), saved).is_err());
    assert_eq!(
        for_follow_up(Some(&store_dir), &follow_up).unwrap()[1].role,
        Role::Lld
    );
    assert_eq!(fs::read_dir(&follow_up.repo).unwrap().count(), 0);
    fs::remove_dir_all(dir).unwrap();
}
#[test]
fn audit_and_markdown_export_omit_provider_echoes_and_private_override_notes() {
    use crate::factory::telemetry::{AuditActor, export_audit_markdown};
    let mut store = FactoryStore::default();
    let private = "Sentinel text from an attached design file";
    let mut task = intent(Path::new("/fixture"));
    add_bytes(&mut task.attachments, "prd.txt", private.as_bytes().into()).unwrap();
    let task_id = task.id.clone();
    let mut run = FactoryRun::from_intent(&task, store.blueprint("feature-delivery").unwrap(), 1);
    let run_id = run.id.clone();
    run.evidence.scorecard.override_note = Some(private.into());
    store.insert_new_intent(task);
    store.runs.push(run);
    for kind in [
        "worker_scheduled",
        "stage_failed",
        "repair_loop",
        "run_failed",
        "gate_overridden",
        "host_actions_approved",
        "revision_requested",
    ] {
        store.record_audit(
            AuditActor::System,
            kind,
            format!("Some error or note: {private}"),
            Some(run_id.clone()),
            Some(task_id.clone()),
            Some(Capability::Build),
        );
        let e = store.audit.last().unwrap();
        assert_eq!(e.intent_id.as_ref(), Some(&task_id));
        assert_eq!(e.kind, kind);
        assert!(!e.summary.contains(private));
    }
    store.record_audit(
        AuditActor::System,
        "stage_failed",
        "Ordinary failure",
        None,
        Some("unrelated".into()),
        None,
    );
    assert_eq!(store.audit.last().unwrap().summary, "Ordinary failure");
    let export = export_audit_markdown(&store.intents, &store.runs, &store.audit, 1);
    assert!(!export.contains(private));
    assert_eq!(
        store.runs[0].evidence.scorecard.override_note.as_deref(),
        Some(private)
    );
}

#[test]
fn duplicates_limits_and_unsupported_text_are_explicit_and_atomic() {
    let mut files = vec![];
    let blob: Arc<[u8]> = vec![0; MAX_FILE].into();
    add_bytes(&mut files, "prd-large.bin", blob.clone()).unwrap();
    assert!(
        add_bytes(&mut files, "prd-large.bin", Arc::from([]))
            .unwrap_err()
            .contains("already attached")
    );
    assert!(
        add_bytes(&mut files, "another.bin", blob)
            .unwrap_err()
            .contains("3 MiB")
    );
    assert!(
        add_bytes(&mut files, "too-big.md", vec![0; MAX_FILE + 1].into())
            .unwrap_err()
            .contains("2 MiB")
    );
    assert_eq!(files.len(), 1);
    for (name, bytes) in [
        ("raw.md", &b"\xff"[..]),
        ("manual.pdf", b"%PDF ASCII"),
        ("formula.xlsx", b"private text"),
        ("escape.log", b"\x1b"),
        ("binary.json", b"\0"),
        ("modal.txt", "\u{202e}overridden".as_bytes()),
    ] {
        add_bytes(&mut files, name, bytes.into()).unwrap();
        assert!(files.last().unwrap().worker_text().is_none());
        assert!(files.last().unwrap().preview().is_none());
    }
    add_bytes(&mut files, "RULES.yaml", b"{}\n".as_slice().into()).unwrap();
    assert_eq!(files[7].role, Role::CodingRules);
    assert!(
        add_bytes(&mut files, "nine.log", Arc::from([]))
            .unwrap_err()
            .contains("8-file")
    );
    files.remove(0);
    assert!(add_bytes(&mut files, "../evil.txt", Arc::from([])).is_err());
    add_bytes(&mut files, "safe.txt", Arc::from([])).unwrap();
    assert_eq!(files.last().unwrap().worker_text(), Some(""));
}

#[test]
fn missing_changed_malformed_and_linked_files_fail_closed() {
    let dir = temp();
    let mut t = intent(&dir);
    assert!(add_selected(&mut t.attachments, &dir.join("absent")).is_err());
    assert!(add_selected(&mut t.attachments, &dir).is_err());
    add_bytes(&mut t.attachments, "brief.txt", b"abc".as_slice().into()).unwrap();
    assert!(save_originals(Some(&dir.join("absent")), &mut t).is_err());
    let mut original = t.clone();
    save_originals(Some(&dir), &mut t).unwrap();
    assert!(
        save_originals(Some(&dir), &mut original).is_err(),
        "never overwrite an existing pack"
    );
    let pack = pack_path(&dir, &t.id).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&pack).unwrap().permissions().mode() & 0o077, 0);
    }
    fs::write(&pack, b"xyz").unwrap();
    assert!(for_follow_up(Some(&dir), &t).is_err());
    t.attachments[0].size = usize::MAX;
    assert!(for_follow_up(Some(&dir), &t).is_err());
    t.attachments[0].size = 3;
    t.id = "../outside".into();
    assert!(for_follow_up(Some(&dir), &t).is_err());
    #[cfg(unix)]
    {
        let l = dir.join("sensitive-link");
        std::os::unix::fs::symlink(&pack, &l).unwrap();
        assert!(add_selected(&mut vec![], &l).is_err());
        assert!(export(&original.attachments[0], &l).is_err());
        assert_eq!(fs::read(&pack).unwrap(), b"xyz");
    }
    fs::remove_dir_all(dir).unwrap();
}
