//! Real disposable linked worktrees. No network, PR, install or provider actions.
use super::*;
use std::{fs, os::unix::fs::PermissionsExt};

fn git(cwd: &Path, args: &[&str]) -> Vec<u8> {
    let out = Command::new("git")
        .current_dir(cwd)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "--no-optional-locks",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgSign=false",
            "-c",
            "maintenance.auto=false",
            "-c",
            "gc.auto=0",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "fixture failed: {args:?}");
    out.stdout
}
struct Repo {
    tmp: PathBuf,
    lane: Lane,
}
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.tmp);
    }
}
impl Repo {
    fn new() -> Self {
        let tmp = std::env::temp_dir().join(format!("pui-factory-git-{}", uuid::Uuid::new_v4()));
        let source = tmp.join("source");
        fs::create_dir_all(&source).unwrap();
        git(&source, &["init", "--quiet", "--template=", "-b", "main"]);
        git(&source, &["config", "user.name", "Factory Fixture"]);
        git(
            &source,
            &["config", "user.email", "factory@example.invalid"],
        );
        for f in ["edit", "old", "mode", "existing"] {
            fs::write(source.join(f), "baseline\n").unwrap();
        }
        fs::write(source.join(".gitignore"), "generated\n").unwrap();
        git(
            &source,
            &["add", "--", ".gitignore", "edit", "old", "mode", "existing"],
        );
        git(&source, &["commit", "-qm", "baseline"]);
        let root = tmp.join("lane");
        let lane = Lane::provision(&source, &root, "factory/fixture").unwrap();
        Self { tmp, lane }
    }
    fn state(&self) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let dir =
            String::from_utf8(git(&self.lane.root, &["rev-parse", "--absolute-git-dir"])).unwrap();
        (
            git(&self.lane.root, &["rev-parse", "HEAD"]),
            fs::read(Path::new(dir.trim()).join("index")).unwrap(),
            git(
                &self.lane.root,
                &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
            ),
        )
    }
    fn candidate(&self) -> Candidate {
        Candidate::capture(&self.lane).unwrap()
    }
}
#[test]
fn review_recovery_verifies_the_original_candidate_and_does_not_replay_checks() {
    let repo = Repo::new();
    let mut app = fixture();
    let id = run(&mut app, Capability::Evaluate);
    let candidate = repo.candidate();
    let marker = repo.tmp.join("must-not-run");
    app.factory.store.intents[0].repo = repo.lane.repo.clone();
    app.factory.store.intents[0].acceptance_criteria.push(
        crate::factory::intent::AcceptanceCriterion::new(
            "CHK-1",
            "Synthetic saved receipt",
            Some(format!("touch {}", marker.display())),
        ),
    );
    let r = &mut app.factory.store.runs[0];
    r.repo = repo.lane.repo.clone();
    r.worktree = Some(repo.lane.root.clone());
    r.branch = Some(repo.lane.branch.clone());
    r.evidence.git_candidate = Some((candidate.lane.head.clone(), candidate.tree.clone()));
    r.evidence.frozen_checks = Some(vec![(
        "CHK-1".into(),
        format!("touch {}", marker.display()),
    )]);
    r.evidence.checks.push(CheckEvidence {
        id: "CHK-1".into(),
        command: format!("touch {}", marker.display()),
        passed: true,
        exit_code: 0,
        duration_ms: 1,
        output_excerpt: "fixture receipt".into(),
        ran_at: 1,
    });
    let ctx = app.agents.factory_runs.get_mut(&id).unwrap();
    ctx.candidate = Some(candidate);
    ctx.lane = Some(repo.lane.clone());
    app.launch_capability_agent(&id, 0);
    let aid = worker(&app, &id);
    app.factory.store.policy.auto_restart_readonly_worker = true;
    app.agents.parked.get_mut(&aid).unwrap().client =
        Some(rpc::Client::process_fixture(app.ctx.clone()));
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.factory.store.runs[0]
        .review_checkpoint
        .as_ref()
        .unwrap()
        .worker_pid
        .is_none()
    {
        assert!(Instant::now() < deadline);
        app.poll_factory();
        std::thread::sleep(Duration::from_millis(10));
    }
    // This is the supervisor-observed PID of the actual review transport, not an unrelated process.
    app.agents
        .parked
        .get_mut(&aid)
        .unwrap()
        .client
        .as_mut()
        .unwrap()
        .send(json!({"type":"fixture_review_exit"}))
        .unwrap();
    while !app.factory.review_transport_lost.contains(&aid) {
        assert!(Instant::now() < deadline);
        app.poll_other_agents();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        app.factory.store.runs[0]
            .review_checkpoint
            .as_ref()
            .unwrap()
            .usage_confirmed
    );
    app.poll_factory();
    assert!(app.factory.pending_host_runs.contains(&id));
    let (_, receiver) = app.factory.host_rx.pop().unwrap();
    let result = receiver.recv_timeout(Duration::from_secs(30)).unwrap();
    app.handle_factory_host_result(result);
    assert_eq!(app.factory.store.runs[0].recovery_attempts, 1);
    assert_ne!(worker(&app, &id), aid);
    assert_eq!(app.factory.store.runs[0].total_cost_usd, 0.25);
    assert_eq!(app.factory.store.runs[0].stages[0].cost_usd, 0.);
    assert_eq!(app.factory.store.runs[0].stages[0].attempt, 2);
    assert!(app.factory.host_rx.is_empty());
    assert!(!marker.exists());
    let cp = app.factory.store.runs[0].review_checkpoint.clone().unwrap();
    fs::write(repo.lane.root.join("edit"), "newer work").unwrap();
    assert!(
        super::super::recovery::verify_checkpoint(
            &repo.lane.repo,
            &repo.lane.root,
            &repo.lane.branch,
            &cp
        )
        .is_err()
    );
}
#[test]
fn relaunch_recovery_requires_matching_session_id_and_explicit_check_completion() {
    let repo = Repo::new();
    let dir = repo.tmp.join("store");
    let session = repo.tmp.join("source.jsonl");
    fs::write(&session, "fixture").unwrap();
    let mut original = fixture();
    original.factory.open_store(dir.clone());
    original.state.session_file = Some(session.display().to_string());
    original.state.session_id = Some("session-a".into());
    assert!(original.sync.claim(&session).unwrap());
    let id = run(&mut original, Capability::Evaluate);
    let base = factory_lane_base(Some(&dir));
    let lane = provision_factory_worktree(&base, &repo.lane.repo, &id, "Relaunch fixture").unwrap();
    let candidate = Candidate::capture(&lane).unwrap();
    original.factory.store.intents[0].repo = lane.repo.clone();
    let r = &mut original.factory.store.runs[0];
    r.repo = lane.repo.clone();
    r.branch = Some(lane.branch.clone());
    r.worktree = Some(lane.root.clone());
    r.evidence.git_candidate = Some((lane.head.clone(), candidate.tree.clone()));
    let ctx = original.agents.factory_runs.get_mut(&id).unwrap();
    ctx.candidate = Some(candidate);
    ctx.lane = Some(lane);
    original.launch_capability_agent(&id, 0);
    assert!(
        original.factory.store.runs[0].review_checkpoint.is_none(),
        "empty receipts without a completed host manifest cannot recover"
    );
    original.factory.store.runs[0].evidence.frozen_checks = Some(vec![]);
    let aid = worker(&original, &id);
    let intent = original.factory.store.intents[0].clone();
    original.capture_review_checkpoint(0, 0, &intent, &aid);
    original.factory.store.policy.recover_on_relaunch = true;
    original.agents.parked.get_mut(&aid).unwrap().client =
        Some(rpc::Client::process_fixture(original.ctx.clone()));
    let limit = Instant::now() + Duration::from_secs(10);
    while original.factory.store.runs[0]
        .review_checkpoint
        .as_ref()
        .unwrap()
        .worker_pid
        .is_none()
    {
        assert!(Instant::now() < limit);
        original.poll_factory();
        std::thread::sleep(Duration::from_millis(10));
    }
    // Loss of the transient run context is not loss of the RPC worker. A matching
    // supervised live process is reattached with no new worker, cost or attempt.
    original.agents.parked.get_mut(&aid).unwrap().connected = true;
    original.agents.factory_runs.remove(&id);
    let workers_before = original.agents.nodes.len();
    original.poll_factory();
    assert!(original.factory.pending_host_runs.contains(&id));
    let (_, rx) = original.factory.host_rx.pop().unwrap();
    original.handle_factory_host_result(rx.recv_timeout(Duration::from_secs(30)).unwrap());
    assert_eq!(original.factory.store.runs[0].recovery_attempts, 0);
    assert_eq!(worker(&original, &id), aid);
    assert_eq!(original.agents.nodes.len(), workers_before);
    assert!(
        original
            .factory
            .store
            .audit
            .iter()
            .any(|e| e.kind == "worker_reattached")
    );
    original
        .agents
        .parked
        .get_mut(&aid)
        .unwrap()
        .client
        .as_mut()
        .unwrap()
        .send(json!({"type":"fixture_review_exit"}))
        .unwrap();
    while !original.factory.review_transport_lost.contains(&aid) {
        assert!(Instant::now() < limit);
        original.poll_other_agents();
        std::thread::sleep(Duration::from_millis(10));
    }
    original.factory.persist();
    drop(original);
    let raw = fs::read(dir.join("state.json")).unwrap();
    for (session_id, works) in [("session-b", false), ("session-a", true)] {
        fs::write(dir.join("state.json"), &raw).unwrap();
        let mut next = fixture();
        next.state.session_file = Some(session.display().to_string());
        next.state.session_id = Some(session_id.into());
        assert!(next.sync.claim(&session).unwrap());
        next.factory.open_store(dir.clone());
        next.poll_factory();
        if works {
            assert!(next.factory.pending_host_runs.contains(&id));
            let (_, rx) = next.factory.host_rx.pop().unwrap();
            next.handle_factory_host_result(rx.recv_timeout(Duration::from_secs(30)).unwrap());
            assert_eq!(next.factory.store.runs[0].stages[0].attempt, 2);
            assert_eq!(next.factory.store.runs[0].status, RunStatus::Running);
            assert_eq!(next.factory.store.runs[0].total_cost_usd, 0.25);
        } else {
            assert!(next.factory.store.runs[0].review_required);
            // Kept for a manual resume, which still refuses the wrong chat.
            assert!(
                next.factory.store.runs[0]
                    .review_checkpoint
                    .as_ref()
                    .is_some_and(|cp| cp.interrupted)
            );
            next.resume_factory_review(&id);
            assert_eq!(next.factory.store.runs[0].status, RunStatus::Failed);
            assert!(next.factory.error.is_some());
            assert!(next.factory.host_rx.is_empty());
            assert_eq!(next.agents.nodes.len(), 1);
        }
    }
}
#[test]
fn recovery_does_not_treat_missing_pid_or_live_pid_as_death() {
    assert!(!super::super::recovery::old_process_gone(None));
    assert!(!super::super::recovery::old_process_gone(Some(
        std::process::id()
    )));
}
#[test]
fn verified_tree_covers_renames_untracked_binary_and_mode_and_publishes_without_touching_source() {
    let repo = Repo::new();
    let root = &repo.lane.root;
    fs::write(root.join("edit"), "verified\n").unwrap();
    git(root, &["mv", "old", "new name"]);
    fs::write(root.join("binary"), [0, 42, 255]).unwrap();
    fs::write(root.join("text"), "ghp_fixture_not_a_credential\n").unwrap();
    fs::set_permissions(root.join("mode"), fs::Permissions::from_mode(0o755)).unwrap();
    let before = repo.state();
    let candidate = repo.candidate();
    let (checks, diff, findings) = evaluate_candidate(
        &candidate,
        &[("AC".into(), "test -x mode && test -f binary".into())],
        &Default::default(),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(checks[0].passed);
    assert_eq!(
        diff.changed_files,
        ["binary", "edit", "mode", "new name", "old", "text"]
    );
    assert!(findings.iter().any(|f| f.path.as_deref() == Some("text")));
    let plan = prepare_release_plan(&candidate, "Reviewed tree".into(), false, None).unwrap();
    assert_eq!(
        repo.state(),
        before,
        "preparing evidence and consent does not stage or publish"
    );
    fs::write(root.join("generated"), "ignored concurrent build output").unwrap();
    fs::write(repo.lane.repo.join("edit"), "source staged work").unwrap();
    git(&repo.lane.repo, &["add", "--", "edit"]);
    let source_index = fs::read(repo.lane.repo.join(".git/index")).unwrap();
    let oid = plan.oid.clone();
    execute_release_job(&candidate, plan).unwrap();
    assert_eq!(
        git(root, &["rev-parse", "HEAD"]),
        format!("{oid}\n").as_bytes()
    );
    assert_eq!(
        git(root, &["rev-parse", "HEAD^{tree}"]),
        format!("{}\n", candidate.tree).as_bytes()
    );
    assert_eq!(git(root, &["show", "HEAD:binary"]), [0, 42, 255]);
    assert!(git(root, &["ls-tree", "HEAD", "--", "mode"]).starts_with(b"100755"));
    assert!(repo.state().2.is_empty());
    assert_eq!(
        fs::read(repo.lane.repo.join(".git/index")).unwrap(),
        source_index
    );
    assert_eq!(
        fs::read(root.join("generated")).unwrap(),
        b"ignored concurrent build output"
    );
}
#[test]
fn stale_content_and_index_are_refused_with_concurrent_work_unchanged() {
    let repo = Repo::new();
    let root = &repo.lane.root;
    fs::write(root.join("binary"), [0, 1, 2]).unwrap();
    fs::write(root.join("edit"), "verified").unwrap();
    let candidate = repo.candidate();
    let plan = prepare_release_plan(&candidate, "Verified".into(), false, None).unwrap();
    let refuse = || {
        let state = repo.state();
        assert!(execute_release_job(&candidate, plan.clone()).is_err());
        assert_eq!(repo.state(), state);
    };
    fs::write(root.join("binary"), [0, 1, 3]).unwrap();
    refuse();
    fs::write(root.join("binary"), [0, 1, 2]).unwrap();
    fs::set_permissions(root.join("mode"), fs::Permissions::from_mode(0o755)).unwrap();
    refuse();
    fs::set_permissions(root.join("mode"), fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(root.join("added later"), "do not stage").unwrap();
    refuse();
    fs::remove_file(root.join("added later")).unwrap();
    fs::rename(root.join("existing"), root.join("other")).unwrap();
    refuse();
    fs::rename(root.join("other"), root.join("existing")).unwrap();
    git(root, &["add", "--", "edit"]);
    refuse();
    fs::write(root.join("edit"), "partially staged").unwrap();
    assert!(Candidate::capture(&repo.lane).is_err());
    refuse();
    assert_eq!(git(root, &["show", ":edit"]), b"verified");
}
#[test]
fn changed_during_check_or_between_consent_and_check_never_reports_verification() {
    let repo = Repo::new();
    let candidate = repo.candidate();
    let checks = vec![
        ("mutate".into(), "printf changed > edit".into()),
        ("later".into(), "touch second-check-ran".into()),
    ];
    assert!(
        evaluate_candidate(
            &candidate,
            &checks,
            &Default::default(),
            &AtomicBool::new(false)
        )
        .is_err()
    );
    let guard = vec![("first".into(), "touch second-check-ran".into())];
    assert!(
        evaluate_candidate(
            &candidate,
            &guard,
            &Default::default(),
            &AtomicBool::new(false)
        )
        .is_err()
    );
    assert!(!repo.lane.root.join("second-check-ran").exists());
    assert_eq!(fs::read(repo.lane.root.join("edit")).unwrap(), b"changed");
}
#[test]
fn wrong_repo_branch_head_or_locked_index_cannot_receive_approved_commit() {
    let repo = Repo::new();
    let other = Repo::new();
    let root = &repo.lane.root;
    assert!(Lane::inspect(&other.lane.repo, root, "factory/fixture").is_err());
    assert!(Lane::inspect(&repo.lane.repo, &repo.lane.repo, "factory/fixture").is_err());
    fs::write(root.join("edit"), "verified").unwrap();
    let candidate = repo.candidate();
    let plan = prepare_release_plan(&candidate, "verified".into(), false, None).unwrap();
    let dir = String::from_utf8(git(root, &["rev-parse", "--absolute-git-dir"])).unwrap();
    let lock = Path::new(dir.trim()).join("index.lock");
    fs::write(&lock, "owned by someone else").unwrap();
    assert!(execute_release_job(&candidate, plan.clone()).is_err());
    assert_eq!(fs::read(&lock).unwrap(), b"owned by someone else");
    fs::remove_file(lock).unwrap();
    git(root, &["switch", "-qc", "factory/other"]);
    let before = repo.state();
    assert!(execute_release_job(&candidate, plan.clone()).is_err());
    assert_eq!(repo.state(), before);
    git(root, &["switch", "-q", "factory/fixture"]);
    git(
        root,
        &["commit", "--allow-empty", "-qm", "unrelated head advance"],
    );
    let before = repo.state();
    assert!(execute_release_job(&candidate, plan).is_err());
    assert_eq!(repo.state(), before);
    assert_eq!(fs::read(root.join("edit")).unwrap(), b"verified");
}
#[test]
fn push_consent_lists_exact_commit_and_destination_and_withholding_it_publishes_nothing() {
    let repo = Repo::new();
    let root = &repo.lane.root;
    let endpoint = repo.tmp.join("not-a-server");
    git(
        root,
        &["remote", "add", "origin", endpoint.to_str().unwrap()],
    );
    fs::write(root.join("edit"), "verified").unwrap();
    let candidate = repo.candidate();
    let plan =
        prepare_release_plan(&candidate, "feat(factory): Fixture".into(), true, None).unwrap();
    let before = repo.state();
    let mut app = fixture();
    let id = run(&mut app, Capability::Release);
    let run = &mut app.factory.store.runs[0];
    run.repo = repo.lane.repo.clone();
    run.worktree = Some(root.clone());
    run.branch = Some(repo.lane.branch.clone());
    let mut eval = orchestrator::StageExecution::pending(Capability::Evaluate);
    eval.status = StageStatus::Passed;
    eval.artifact = "VERDICT: PASS".into();
    run.stages.insert(0, eval);
    run.current_stage_idx = 1;
    run.evidence.git_candidate = Some((candidate.lane.head.clone(), candidate.tree.clone()));
    let ctx = app.agents.factory_runs.get_mut(&id).unwrap();
    ctx.lane = Some(repo.lane.clone());
    ctx.candidate = Some(candidate.clone());
    ctx.release_plan = Some(plan.clone());
    app.advance_factory_run(&id, true);
    let gate = &app.factory.store.runs[0]
        .pending_gate
        .as_ref()
        .unwrap()
        .reason;
    for text in [
        plan.oid.as_str(),
        endpoint.to_str().unwrap(),
        "refs/heads/factory/fixture",
        "no PR or Auto-fix",
    ] {
        assert!(gate.contains(text), "missing {text}");
    }
    assert!(app.factory_host_consent_pending(&id));
    app.cancel_factory_run(&id);
    assert!(app.factory.host_rx.is_empty());
    assert_eq!(repo.state(), before);
    assert!(!endpoint.exists());
    // Replacing the remote between consent and execution refuses even local publication.
    git(
        root,
        &[
            "remote",
            "set-url",
            "origin",
            repo.tmp.join("elsewhere").to_str().unwrap(),
        ],
    );
    assert!(
        execute_release_job(&candidate, plan)
            .unwrap_err()
            .contains("destination changed")
    );
    assert_eq!(repo.state(), before);
}
#[test]
fn evaluator_pass_is_not_accepted_after_a_concurrent_edit() {
    let repo = Repo::new();
    let mut app = fixture();
    let id = run(&mut app, Capability::Evaluate);
    let context = app.agents.factory_runs.get_mut(&id).unwrap();
    context.lane = Some(repo.lane.clone());
    context.candidate = Some(repo.candidate());
    app.launch_capability_agent(&id, 0);
    let aid = worker(&app, &id);
    let chat = app.agents.parked.get_mut(&aid).unwrap();
    chat.state.pending = false;
    chat.state.messages.push(Message {
        role: "assistant".into(),
        text: "VERDICT: PASS".into(),
        ..Default::default()
    });
    fs::write(repo.lane.root.join("edit"), "after checks, during review").unwrap();
    app.agents.nodes.get_mut(&aid).unwrap().settled = true;
    app.poll_factory();
    assert!(app.factory.pending_host_runs.contains(&id));
    let (_, rx) = app.factory.host_rx.pop().unwrap();
    app.handle_factory_host_result(rx.recv_timeout(Duration::from_secs(15)).unwrap());
    assert_eq!(app.factory.store.runs[0].status, RunStatus::Failed);
    assert!(app.factory.store.runs[0].stages[0].artifact.is_empty());
    assert!(
        app.factory.store.runs[0]
            .error
            .as_deref()
            .unwrap()
            .contains("changed")
    );
}
#[test]
fn override_cannot_substitute_for_missing_candidate() {
    let mut app = fixture();
    let id = run(&mut app, Capability::Release);
    app.factory.store.runs[0]
        .evidence
        .scorecard
        .apply_human_override("fixture rationale");
    app.advance_factory_run(&id, true);
    assert_eq!(app.factory.store.runs[0].status, RunStatus::Failed);
    assert!(!app.factory_host_consent_pending(&id));
    assert!(app.factory.host_rx.is_empty());
}

#[test]
fn a_release_whose_push_failed_can_be_retried_without_a_second_commit() {
    let repo = Repo::new();
    let root = &repo.lane.root;
    fs::write(root.join("edit"), "verified").unwrap();
    let candidate = repo.candidate();
    let plan = prepare_release_plan(&candidate, "Verified".into(), false, None).unwrap();
    execute_release_job(&candidate, plan.clone()).unwrap();
    let head = git(root, &["rev-parse", "HEAD"]);
    execute_release_job(&candidate, plan.clone()).unwrap();
    assert_eq!(git(root, &["rev-parse", "HEAD"]), head);
    // The rebuilt plan keeps the commit and looks up the destination again.
    let again =
        prepare_release_plan(&candidate, "Verified".into(), false, Some(&plan.oid)).unwrap();
    assert_eq!(again.oid, plan.oid);
    execute_release_job(&candidate, again).unwrap();
    assert_eq!(git(root, &["rev-parse", "HEAD"]), head);
    assert!(Candidate::capture(&repo.lane).is_err());
    let next = capture_after_release(&repo.lane, Some(&plan.oid)).unwrap();
    assert_eq!(next.lane.head, plan.oid);
}
