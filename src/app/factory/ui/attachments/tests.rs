use super::*;
use crate::factory::{
    FactoryStore,
    orchestrator::{FactoryRun, build_capability_prompt},
};
use std::{fs, time::Duration};

fn temp() -> PathBuf {
    let root = std::env::temp_dir().join(format!("pui-attachment-native-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    root
}
fn setup(root: &Path) -> Pui {
    let ctx = egui::Context::default();
    let mut p = Pui::new(
        &eframe::CreationContext::_new_kittest(ctx),
        crate::Options::default(),
    );
    p.state.provider = "test".into();
    p.state.model = "fixture".into();
    p.connected = true;
    p.loading_chat = false;
    p.client = Some(rpc::Client::stub());
    p.factory.open_store(root.join("store"));
    p.factory.draft.reset(AutonomyMode::GateOnRelease, 5.0, &[]);
    p.factory.draft.title = "Native attachment fixture".into();
    p.factory.draft.objective = "Verify intake without dispatch".into();
    p.factory.draft.criteria_lines = "Files are task-owned".into();
    p.factory.draft.design_rules = "Keep the fixture modular".into();
    p.factory.draft.target_repo = Some(root.join("repo"));
    fs::create_dir(root.join("repo")).unwrap();
    p
}
#[test]
fn native_submission_reopen_worker_input_and_removal_do_not_leak_into_audit_or_repo() {
    let root = temp();
    let mut p = setup(&root);
    let local = root.join("PRD.txt");
    fs::write(&local, b"Confidential fixture brief").unwrap();
    files::add_selected(&mut p.factory.draft.attachments, &local).unwrap();
    files::add_bytes(
        &mut p.factory.draft.attachments,
        "diagram.pdf",
        b"binary secret fixture".as_slice().into(),
    )
    .unwrap();
    p.factory.draft.attachments[0].role = Role::Lld;
    let id = p.submit_factory_intent(false).unwrap();
    assert!(p.factory.store.runs.is_empty() && p.factory.draft.attachments.is_empty());
    let dir = p.factory.store_dir.as_deref().unwrap();
    let saved = FactoryStore::load_from(dir).unwrap();
    let task = &saved.intents[0];
    assert_eq!(task.id, id);
    assert_eq!(task.status, IntentStatus::Draft);
    assert_eq!(task.attachments[0].role, Role::Lld);
    let bp = saved.blueprint(&task.blueprint_id).unwrap();
    let run = FactoryRun::from_intent(task, bp, 1);
    let prompt = build_capability_prompt(task, &run, Capability::Build, "");
    assert!(
        prompt.contains("Confidential fixture brief")
            && prompt.contains("Keep the fixture modular")
    );
    assert!(prompt.contains("diagram.pdf") && !prompt.contains("binary secret fixture"));
    let audit = serde_json::to_string(&saved.audit).unwrap();
    assert!(
        !audit.contains("Confidential")
            && !audit.contains("binary secret")
            && !audit.contains("PRD.txt")
    );
    assert_eq!(fs::read_dir(root.join("repo")).unwrap().count(), 0);
    let pack = dir.join(format!("{id}.attachments"));
    assert!(pack.is_file());
    p.apply_factory_confirm(FactoryConfirm::RemoveIntent {
        id,
        title: task.title.clone(),
    });
    assert!(!pack.exists());
    drop(p);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn failed_persistence_preserves_the_draft_without_an_orphan_admission_pack_or_audit() {
    let root = temp();
    let mut p = setup(&root);
    files::add_bytes(
        &mut p.factory.draft.attachments,
        "notes.md",
        b"private draft".as_slice().into(),
    )
    .unwrap();
    let dir = root.join("store");
    fs::create_dir(dir.join("state.json")).unwrap();
    let before = p.factory.store.audit.len();
    assert!(p.submit_factory_intent(true).is_err());
    assert!(p.factory.storage_blocked().is_some());
    assert!(
        p.factory.store.runs.is_empty()
            && p.factory.store.intents.is_empty()
            && p.factory.admissions.is_empty()
    );
    assert_eq!(p.factory.store.audit.len(), before);
    assert!(
        p.factory.draft.open && p.factory.draft.attachments[0].preview() == Some("private draft")
    );
    assert!(!fs::read_dir(dir).unwrap().any(|e| {
        e.unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".attachments")
    }));
    drop(p);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn native_drop_target_is_scoped_at_narrow_width_and_keeps_multifile_input() {
    let root = temp();
    let local = root.join("Outside-HLD.md");
    fs::write(&local, b"fixture").unwrap();
    for mode in [theme::Theme::Dark, theme::Theme::Light] {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        mode.apply(&ctx);
        let mut form = IntentDraft::default();
        let frame = |form: &mut IntentDraft,
                     at: Option<egui::Pos2>,
                     dropped_files: Vec<egui::DroppedFile>,
                     blocked: bool| {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(350.0, 710.0),
                )),
                events: at.into_iter().map(egui::Event::PointerMoved).collect(),
                dropped_files,
                ..Default::default()
            };
            let mut zone = egui::Rect::NOTHING;
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    zone = draft(ui, form, blocked.then_some("Demo workspace"));
                });
            });
            zone
        };
        let zone = frame(&mut form, None, vec![], false);
        let dropped = || {
            vec![
                egui::DroppedFile {
                    path: Some(local.clone()),
                    ..Default::default()
                },
                egui::DroppedFile {
                    name: "diagram.pdf".into(),
                    bytes: Some(b"%PDF".as_slice().into()),
                    ..Default::default()
                },
            ]
        };
        frame(
            &mut form,
            Some(zone.left_bottom() + egui::vec2(0., 40.)),
            dropped(),
            false,
        );
        assert!(!form.attachment_intake.busy() && form.attachments.is_empty());
        frame(&mut form, Some(zone.center()), dropped(), true);
        assert!(
            !form.attachment_intake.busy() && form.attachments.is_empty(),
            "Demo mode must not read dropped paths"
        );
        frame(&mut form, Some(zone.center()), dropped(), false);
        if let Some(rx) = form.attachment_intake.pending.take() {
            let (files, err) = rx.recv_timeout(Duration::from_secs(3)).unwrap();
            assert!(err.is_empty());
            form.attachments = files;
        }
        assert_eq!(form.attachments.len(), 2);
        assert_eq!(form.attachments[0].role, Role::Hld);
        assert_eq!(form.attachments[0].worker_text(), Some("fixture"));
        assert!(form.attachments[1].worker_text().is_none());
        frame(&mut form, None, vec![], false);
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn selecting_a_synced_ticket_keeps_edits_files_and_source_repo_without_dispatch() {
    let root = temp();
    let mut p = setup(&root);
    let draft = &mut p.factory.draft;
    draft.objective.clear();
    draft.raw_intake = "Keep original user notes".into();
    files::add_bytes(
        &mut draft.attachments,
        "design.yml",
        b"private".as_slice().into(),
    )
    .unwrap();
    let mut ticket = crate::jira::Ticket {
        key: "ENG-42".into(),
        url: String::new(),
    };
    let mut details = crate::jira::Status {
        summary: "Ticket summary".into(),
        description: "Ticket objective".into(),
        ..Default::default()
    };
    draft.fill_from_ticket(&ticket, &details);
    assert_eq!(draft.trigger_ticket, "ENG-42");
    assert_eq!(draft.title, "Native attachment fixture");
    assert_eq!(draft.objective, "Ticket objective");
    ticket.key = "ENG-99".into();
    details.description = "Changed".into();
    draft.fill_from_ticket(&ticket, &details);
    assert_eq!(draft.trigger_ticket, "ENG-99");
    assert_eq!(draft.objective, "Ticket objective");
    assert_eq!(draft.raw_intake, "Keep original user notes");
    assert_eq!(draft.attachments[0].worker_text(), Some("private"));
    assert_eq!(draft.target_repo, Some(root.join("repo")));
    assert!(
        draft.refining_agent.is_none()
            && p.factory.admissions.is_empty()
            && p.factory.store.intents.is_empty()
    );
    drop(p);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn pending_picker_must_finish_before_submitting_and_reset_cannot_adopt_stale_selection() {
    let root = temp();
    let mut p = setup(&root);
    let (tx, rx) = mpsc::channel();
    p.factory.draft.attachment_intake.pending = Some(rx);
    assert!(
        p.submit_factory_intent(false)
            .unwrap_err()
            .contains("Wait for attachment intake")
    );
    assert!(p.factory.store.intents.is_empty());
    p.factory.draft.reset(AutonomyMode::GateOnRelease, 5.0, &[]);
    assert!(
        tx.send(ingest(
            vec![],
            [Source::Bytes("stale.md".into(), b"stale".as_slice().into())]
        ))
        .is_err()
    );
    assert!(p.factory.draft.attachments.is_empty());
    drop(p);
    fs::remove_dir_all(root).unwrap();
}
