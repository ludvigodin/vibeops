use super::*;
use crate::{
    git,
    local_process::{self, Launch, ProcessManager, Protocol},
    model::*,
    store::Store,
};
use std::{
    fs,
    path::Path,
    process::Command,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

fn command(path: &Path, args: &[&str]) -> String {
    let output = Command::new(local_process::find_program("git").unwrap())
        .current_dir(path)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "user.name=VibeOps Test",
            "-c",
            "user.email=vibeops@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn setup(dir: &Path) -> (Store, Workspace, Project) {
    let store = Store::open(&dir.join("store.sqlite3")).unwrap();
    let workspace = store
        .create_workspace("Studio North".into(), "Company".into())
        .unwrap();
    let project = store
        .create_project(workspace.id.clone(), "Platform".into())
        .unwrap();
    (store, workspace, project)
}

fn add_folder(store: &Store, project: &Project, path: &Path) -> Folder {
    let (path, is_git) = git::register_path(path.to_str().unwrap()).unwrap();
    store
        .add_folder(Folder {
            id: id(),
            workspace_id: project.workspace_id.clone(),
            project_id: project.id.clone(),
            name: path.file_name().unwrap().to_string_lossy().into(),
            path: path.to_str().unwrap().into(),
            is_git,
        })
        .unwrap()
}

fn init_repo(path: &Path) -> String {
    fs::create_dir(path).unwrap();
    command(path, &["init", "-b", "main"]);
    fs::write(path.join("tracked.txt"), "common base\n").unwrap();
    command(path, &["add", "tracked.txt"]);
    command(path, &["commit", "-m", "Base"]);
    command(path, &["rev-parse", "HEAD"])
}

#[test]
fn open_folder_creates_a_project_from_the_folder_name() {
    let dir = tempfile::tempdir().unwrap();
    let (store, workspace, _) = setup(dir.path());
    let repo = dir.path().join("customer-portal");
    init_repo(&repo);
    let (resolved, is_git) = git::register_path(repo.to_str().unwrap()).unwrap();
    assert!(is_git);
    let project = store
        .create_project_named(&workspace.id, resolved.file_name().unwrap().to_str().unwrap())
        .unwrap();
    assert_eq!(project.name, "customer-portal");
    let folder = store
        .add_folder(Folder {
            id: id(),
            workspace_id: workspace.id.clone(),
            project_id: project.id.clone(),
            name: project.name.clone(),
            path: resolved.to_str().unwrap().into(),
            is_git: true,
        })
        .unwrap();
    assert!(folder.is_git);
    assert!(store
        .folder_path_taken(&workspace.id, &folder.path)
        .unwrap());
    let duplicate = store
        .create_project_named(&workspace.id, "customer-portal")
        .unwrap();
    assert_eq!(duplicate.name, "customer-portal (2)");
}

#[test]
fn rescan_folders_promotes_an_ordinary_folder_after_git_init() {
    let dir = tempfile::tempdir().unwrap();
    let (store, workspace, project) = setup(dir.path());
    let ordinary = dir.path().join("notes");
    fs::create_dir(&ordinary).unwrap();
    let folder = add_folder(&store, &project, &ordinary);
    assert!(!folder.is_git);

    command(&ordinary, &["init", "-b", "main"]);
    let scanned = store.workspace_folders(&workspace.id).unwrap();
    assert_eq!(scanned.len(), 1);
    let (_, is_git) = git::register_path(&folder.path).unwrap();
    assert!(is_git);
    let updated = store
        .set_folder_is_git(&workspace.id, &folder.id, is_git)
        .unwrap();
    assert!(updated.is_git);
    assert!(store.folder(&workspace.id, &folder.id).unwrap().is_git);
}

#[test]
fn persists_workspace_data_and_rejects_cross_workspace_ids() {
    let dir = tempfile::tempdir().unwrap();
    let (store, primary, project) = setup(dir.path());
    let other = store
        .create_workspace("Personal".into(), "Personal".into())
        .unwrap();
    let other_project = store
        .create_project(other.id.clone(), "Experiments".into())
        .unwrap();
    let ordinary = dir.path().join("notes");
    fs::create_dir(&ordinary).unwrap();
    let folder = add_folder(&store, &project, &ordinary);
    assert!(!folder.is_git);
    let same_path = add_folder(&store, &other_project, &ordinary);
    assert_eq!(folder.path, same_path.path);
    assert!(store.folder(&other.id, &folder.id).is_err());
    let plan = store
        .save_plan(
            &primary.id,
            None,
            "Roadmap".into(),
            "## Context".into(),
            "todo".into(),
        )
        .unwrap();
    let task = store
        .save_task(
            &primary.id,
            &plan,
            None,
            ["Ship".into(), "Acceptance criteria".into(), "in_progress".into()],
            TaskDetails {
                acceptance: "Ship the dashboard".into(),
                ..TaskDetails::default()
            },
        )
        .unwrap();
    assert!(store
        .save_plan(
            &other.id,
            Some(plan.clone()),
            "Hijack".into(),
            "".into(),
            "done".into()
        )
        .is_err());
    assert!(store.task_for_launch(&other.id, &task).is_err());
    assert!(store
        .save_task(
            &other.id,
            &plan,
            None,
            ["Wrong workspace".into(), "".into(), "done".into()],
            TaskDetails::default(),
        )
        .is_err());
    drop(store);
    let reopened = Store::open(&dir.path().join("store.sqlite3")).unwrap();
    let snapshot = reopened.snapshot().unwrap();
    assert_eq!(snapshot.workspaces.len(), 2);
    assert_eq!(snapshot.folders.len(), 2);
    assert_eq!(snapshot.plans[0].markdown, "## Context");
    assert_eq!(snapshot.tasks[0].status, "in_progress");
}

#[test]
fn git_status_fetch_and_conflict_preview_preserve_the_original_checkout() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _, project) = setup(dir.path());
    let repo = dir.path().join("repository");
    let base = init_repo(&repo);
    let folder = add_folder(&store, &project, &repo);
    assert!(folder.is_git);
    command(&repo, &["switch", "-c", "feature"]);
    fs::write(repo.join("tracked.txt"), "feature\n").unwrap();
    command(&repo, &["commit", "-am", "Feature"]);
    let feature = command(&repo, &["rev-parse", "HEAD"]);
    command(&repo, &["switch", "main"]);
    fs::write(repo.join("tracked.txt"), "main\n").unwrap();
    command(&repo, &["commit", "-am", "Main"]);
    let main = command(&repo, &["rev-parse", "HEAD"]);
    command(&repo, &["mv", "tracked.txt", "renamed file.txt"]);
    fs::write(repo.join("untracked file.txt"), "scratch\n").unwrap();
    let overview = git::status(&repo).unwrap();
    assert_eq!(overview.branch, "main");
    assert!(overview.branches.contains(&"feature".into()));
    assert_eq!(
        overview.changes[0].original_path.as_deref(),
        Some("tracked.txt")
    );
    assert_eq!(overview.changes[0].path, "renamed file.txt");
    assert!(overview
        .changes
        .iter()
        .any(|change| change.path == "untracked file.txt"));
    assert!(git::diff(&repo, "staged", "", "")
        .unwrap()
        .text
        .contains("rename to renamed file.txt"));
    assert!(git::diff(&repo, "compare", "HEAD", "feature")
        .unwrap()
        .text
        .contains("+feature"));
    assert!(git::resolve(&repo, "--help").is_err());
    let clean = git::merge_preview(&repo, &base, "feature").unwrap();
    assert!(clean.clean);
    let preview = git::merge_preview(&repo, "HEAD", "feature").unwrap();
    assert!(!preview.clean);
    assert!(preview.text.contains("tracked.txt"));
    assert_eq!(preview.base, main);
    assert_eq!(preview.incoming, feature);

    let remote = dir.path().join("remote");
    init_repo(&remote);
    command(&remote, &["branch", "candidate"]);
    command(
        &repo,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    command(
        &repo,
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/heads/stomp/*",
        ],
    );
    git::fetch(&repo, "origin").unwrap();
    assert!(git::resolve(&repo, "refs/remotes/origin/candidate").is_ok());
    assert!(git::resolve(&repo, "refs/heads/stomp/candidate").is_err());

    let data = dir.path().canonicalize().unwrap();
    let worktree = git::make_worktree(&store, &data, &folder, "feature").unwrap();
    let checkout = git::checkout_path(&data, &folder, &worktree).unwrap();
    assert_eq!(command(&checkout, &["rev-parse", "HEAD"]), feature);
    assert_eq!(git::status(&checkout).unwrap().branch, "(detached)");
    fs::write(checkout.join("tracked.txt"), "worktree-only edit\n").unwrap();
    assert!(git::diff(&checkout, "working", "", "")
        .unwrap()
        .text
        .contains("+worktree-only edit"));
    assert!(!git::diff(&repo, "working", "", "")
        .unwrap()
        .text
        .contains("worktree-only edit"));
    let relocated = data.join("relocated");
    fs::rename(&checkout, &relocated).unwrap();
    init_repo(&checkout);
    assert!(git::checkout_path(&data, &folder, &worktree)
        .unwrap_err()
        .contains("no longer a worktree"));
    assert_eq!(command(&repo, &["rev-parse", "HEAD"]), main);
    assert!(fs::read_to_string(repo.join("untracked file.txt"))
        .unwrap()
        .contains("scratch"));
    assert_eq!(
        git::status(&repo).unwrap().changes.len(),
        overview.changes.len()
    );

}

#[test]
fn releases_pin_commits_and_require_ordered_local_approvals() {
    let dir = tempfile::tempdir().unwrap();
    let (store, workspace, project) = setup(dir.path());
    let path = dir.path().join("release-repo");
    let initial_commit = init_repo(&path);
    let folder = add_folder(&store, &project, &path);
    let profile_id = store
        .save_profile(
            &workspace.id,
            &folder.id,
            None,
            [
                "Smoke".into(),
                "playwright.config.ts".into(),
                "chromium".into(),
                "".into(),
            ],
        )
        .unwrap();
    let profile = store.profile(&workspace.id, &profile_id).unwrap();
    let item = release::create(
        &store,
        &workspace.id,
        "2026.12",
        vec![PinInput {
            folder_id: folder.id.clone(),
            commit: "main".into(),
            test_profile_id: Some(profile_id),
            ..PinInput::default()
        }],
        true,
    )
    .unwrap();
    command(&path, &["commit", "--allow-empty", "-m", "Later"]);
    assert_eq!(
        store.release(&workspace.id, &item.id).unwrap().pins[0].commit,
        initial_commit
    );
    assert!(release::approve(&store, &workspace.id, &item.id, "production").is_err());
    assert_eq!(store.unverified_pins(&item).unwrap().len(), 1);
    assert!(release::approve(&store, &workspace.id, &item.id, "staging").is_err());
    let run = new_run(&folder, "test", "playwright");
    store.add_run(&run).unwrap();
    let mut report = TestSummary {
        passed: 1,
        failed: 0,
        flaky: 0,
        skipped: 0,
        duration_ms: 21,
        verified_commit: Some(command(&path, &["rev-parse", "HEAD"])),
        profile: Some(profile.clone()),
        report_saved: true,
    };
    store
        .finish_run(&run.id, "succeeded", Some(0), Some(report.clone()))
        .unwrap();
    assert_eq!(store.unverified_pins(&item).unwrap().len(), 1);
    let run = new_run(&folder, "test", "playwright");
    store.add_run(&run).unwrap();
    report.verified_commit = Some(initial_commit.clone());
    store
        .finish_run(&run.id, "succeeded", Some(0), Some(report))
        .unwrap();
    assert!(store.unverified_pins(&item).unwrap().is_empty());
    release::approve(&store, &workspace.id, &item.id, "staging").unwrap();
    assert!(release::approve(&store, &workspace.id, &item.id, "production").is_err());
    let approved = store.release(&workspace.id, &item.id).unwrap();
    assert!(approved.staging_approved_at.is_some());
    let preview = release::Provider::GithubActions
        .preview(
            approved,
            release::Environment::Staging,
            "team/repo/ci.yml",
        )
        .unwrap();
    let wire = serde_json::to_value(preview).unwrap();
    assert_eq!(wire["mode"], "dry_run_only");
    assert_eq!(wire["approved"], true);
    assert_eq!(wire["commits"][0]["commit"], initial_commit);
}

#[cfg(unix)]
fn wait_for_run(store: &Store, run: &Run) -> Run {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let saved = store.run(&run.workspace_id, &run.id).unwrap();
        if saved.status != "running" {
            return saved;
        }
        assert!(Instant::now() < deadline, "run did not finish");
        thread::sleep(Duration::from_millis(25));
    }
}

fn new_run(folder: &Folder, kind: &str, provider: &str) -> Run {
    Run {
        id: id(),
        workspace_id: folder.workspace_id.clone(),
        folder_id: folder.id.clone(),
        task_id: None,
        worktree_id: None,
        kind: kind.into(),
        provider: provider.into(),
        title: "Test session".into(),
        cwd: folder.path.clone(),
        status: "running".into(),
        started_at: now(),
        finished_at: None,
        exit_code: None,
        report: None,
    }
}

#[cfg(unix)]
#[test]
fn supervises_processes_streams_events_and_cancels_their_group() {
    let dir = tempfile::tempdir().unwrap();
    let (store, workspace, project) = setup(dir.path());
    let folder = add_folder(&store, &project, dir.path());
    let manager = ProcessManager::default();
    let report_dir = tempfile::tempdir_in(dir.path()).unwrap();
    fs::write(
        report_dir.path().join("results.json"),
        r#"{"stats":{"expected":3,"skipped":1,"unexpected":0,"flaky":1,"duration":13.6}}"#,
    )
    .unwrap();
    let mut runner = local_process::local_command(Path::new("/bin/sh"), dir.path());
    runner.args([
        "-c",
        "printf 'sample stdout\\n'; printf 'sample stderr\\n' >&2",
    ]);
    let published = Arc::new(Mutex::new(Vec::new()));
    let events = published.clone();
    let run = manager
        .start(
            store.clone(),
            new_run(&folder, "test", "playwright"),
            Launch {
                command: runner,
                protocol: Protocol::Playwright,
                report_dir: Some(report_dir),
                acp: None,
                test_commit: None,
                test_profile: None,
            },
            Arc::new(move |event| events.lock().unwrap().push(event)),
        )
        .unwrap();
    let saved = wait_for_run(&store, &run);
    assert_eq!(saved.report.unwrap()["passed"], 3);
    assert_eq!(saved.status, "succeeded");
    let log = store.events(&workspace.id, &run.id).unwrap();
    assert!(log
        .iter()
        .any(|item| item.stream == "stdout" && item.message == "sample stdout"));
    assert!(log
        .iter()
        .any(|item| item.stream == "stderr" && item.message == "sample stderr"));
    assert!(published
        .lock()
        .unwrap()
        .iter()
        .any(|change| change.event.is_some()));

    let mut child = local_process::local_command(Path::new("/bin/sh"), dir.path());
    child.args(["-c", "sleep 20 & wait"]);
    let run = manager
        .start(
            store.clone(),
            new_run(&folder, "agent", "codex"),
            Launch {
                command: child,
                protocol: Protocol::Codex,
                report_dir: None,
                acp: None,
                test_commit: None,
                test_profile: None,
            },
            Arc::new(|_| {}),
        )
        .unwrap();
    manager.cancel(&run.id).unwrap();
    assert_eq!(wait_for_run(&store, &run).status, "cancelled");
    manager.shutdown();
}

#[cfg(unix)]
#[test]
fn runs_real_playwright_when_a_fixture_is_supplied() {
    let Some(fixture) = std::env::var_os("VIBEOPS_PLAYWRIGHT_FIXTURE") else {
        return;
    };
    let fixture = Path::new(&fixture);
    let dir = tempfile::tempdir().unwrap();
    let (store, workspace, project) = setup(dir.path());
    let folder = add_folder(&store, &project, fixture);
    let profile_id = store
        .save_profile(
            &workspace.id,
            &folder.id,
            None,
            ["Smoke".into(), "".into(), "".into(), "VibeOps smoke".into()],
        )
        .unwrap();
    let profile = store.profile(&workspace.id, &profile_id).unwrap();
    let expected_commit = git::clean_commit(fixture);
    let launch = playwright::prepare(dir.path(), fixture, &profile).unwrap();
    let manager = ProcessManager::default();
    let run = manager
        .start(
            store.clone(),
            new_run(&folder, "test", "playwright"),
            launch,
            Arc::new(|_| {}),
        )
        .unwrap();
    let saved = wait_for_run(&store, &run);
    assert_eq!(
        saved.status,
        "succeeded",
        "{:?}",
        store.events(&workspace.id, &run.id)
    );
    let report = saved.report.unwrap();
    assert_eq!(report["passed"], 1);
    if let Some(expected_commit) = expected_commit {
        assert_eq!(report["verifiedCommit"], expected_commit);
    }
}

#[test]
fn acp_requires_a_read_only_mode_and_denies_tool_permissions() {
    use serde_json::json;
    let mut session = acp::Session::new("/test/path".into(), "Review a test project".into());
    let mut wire = Vec::new();
    session.start(&mut wire).unwrap();
    let init: serde_json::Value = serde_json::from_slice(&wire).unwrap();
    assert_eq!(init["method"], "initialize");
    assert_eq!(init["params"]["clientCapabilities"], json!({}));

    wire.clear();
    session
        .accept(
            &mut wire,
            &json!({"jsonrpc":"2.0","id":0,"result":{"protocolVersion":1}}).to_string(),
        )
        .unwrap();
    let new_session: serde_json::Value = serde_json::from_slice(&wire).unwrap();
    assert_eq!(new_session["method"], "session/new");

    wire.clear();
    session.accept(&mut wire, &json!({"jsonrpc":"2.0","id":1,"result":{
        "sessionId":"fixture","modes":{"currentModeId":"code","availableModes":[{"id":"code"},{"id":"ask"}]}
    }}).to_string()).unwrap();
    let mode: serde_json::Value = serde_json::from_slice(&wire).unwrap();
    assert_eq!(mode["method"], "session/set_mode");
    assert_eq!(mode["params"]["modeId"], "ask");

    wire.clear();
    session
        .accept(
            &mut wire,
            &json!({"jsonrpc":"2.0","id":2,"result":{}}).to_string(),
        )
        .unwrap();
    let prompt: serde_json::Value = serde_json::from_slice(&wire).unwrap();
    assert_eq!(prompt["method"], "session/prompt");
    assert_eq!(
        prompt["params"]["prompt"][0]["text"],
        "Review a test project"
    );

    wire.clear();
    session
        .accept(
            &mut wire,
            &json!({"jsonrpc":"2.0","id":900,"method":"session/request_permission","params":{}})
                .to_string(),
        )
        .unwrap();
    let denied: serde_json::Value = serde_json::from_slice(&wire).unwrap();
    assert_eq!(denied["result"]["outcome"]["outcome"], "cancelled");
    assert!(matches!(
        session.accept(
            &mut wire,
            &json!({"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}).to_string()
        ),
        Ok(Some(acp::Update::Complete))
    ));

    let mut unsafe_agent = acp::Session::new("/test/path".into(), "do not send".into());
    unsafe_agent.start(&mut wire).unwrap();
    unsafe_agent
        .accept(
            &mut wire,
            &json!({"jsonrpc":"2.0","id":0,"result":{"protocolVersion":1}}).to_string(),
        )
        .unwrap();
    wire.clear();
    assert!(unsafe_agent.accept(&mut wire, &json!({"jsonrpc":"2.0","id":1,"result":{
        "sessionId":"fixture","modes":{"currentModeId":"code","availableModes":[{"id":"code"}]}
    }}).to_string()).is_err());
    assert!(wire.is_empty());
}

#[cfg(unix)]
#[test]
fn acp_process_negotiates_and_streams_through_the_shared_supervisor() {
    let dir = tempfile::tempdir().unwrap();
    let (store, workspace, project) = setup(dir.path());
    let folder = add_folder(&store, &project, dir.path());
    let manager = ProcessManager::default();
    let mut process = local_process::local_command(Path::new("/bin/sh"), dir.path());
    // Each response is emitted after the matching JSON-RPC request reaches the child.
    process.args(["-c", r#"
        IFS= read -r line && printf '%s\n' '{"jsonrpc":"2.0","id":0,"result":{"protocolVersion":1}}'
        IFS= read -r line && printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"sessionId":"test","modes":{"currentModeId":"ask"}}}'
        IFS= read -r line && printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"test","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Local ACP fixture"}}}}'
        printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}'
    "#]);
    let run = manager
        .start(
            store.clone(),
            new_run(&folder, "agent", "fixture · ACP"),
            Launch {
                command: process,
                protocol: Protocol::Acp,
                report_dir: None,
                acp: Some(acp::Session::new(
                    folder.path.clone(),
                    "Read-only fixture".into(),
                )),
                test_commit: None,
                test_profile: None,
            },
            Arc::new(|_| {}),
        )
        .unwrap();
    let saved = wait_for_run(&store, &run);
    let events = store.events(&workspace.id, &run.id).unwrap();
    assert_eq!(saved.status, "succeeded", "{events:?}");
    assert!(events
        .iter()
        .any(|item| item.kind == "assistant" && item.message == "Local ACP fixture"));
}

#[test]
fn cursor_hooks_record_scoped_lifecycle_and_deduplicate_receipts() {
    let dir = tempfile::tempdir().unwrap();
    let (store, workspace, project) = setup(dir.path());
    let folder = add_folder(&store, &project, dir.path());
    store.enable_hook(&folder.id).unwrap();
    assert_eq!(store.hook_folders().unwrap()[0].id, folder.id);
    let start = hooks::HookEvent {
        session: "cursor-test".into(),
        event: "sessionStart".into(),
        reason: "".into(),
    };
    let run = store
        .ingest_hook(&folder, "start", &start)
        .unwrap()
        .unwrap();
    assert!(store
        .ingest_hook(&folder, "start", &start)
        .unwrap()
        .is_none());
    let tool = hooks::HookEvent {
        event: "postToolUse".into(),
        session: start.session.clone(),
        reason: "".into(),
    };
    store.ingest_hook(&folder, "tool", &tool).unwrap();
    let end = hooks::HookEvent {
        event: "stop".into(),
        session: start.session.clone(),
        reason: "completed".into(),
    };
    store.ingest_hook(&folder, "end", &end).unwrap();
    assert_eq!(
        store.run(&workspace.id, &run.run_id).unwrap().status,
        "succeeded"
    );
    let follow_up = hooks::HookEvent {
        event: "beforeSubmitPrompt".into(),
        ..start
    };
    store.ingest_hook(&folder, "follow-up", &follow_up).unwrap();
    let active = store.run(&workspace.id, &run.run_id).unwrap();
    assert_eq!(active.status, "running");
    assert!(active.finished_at.is_none());
    let cancelled = hooks::HookEvent {
        reason: "aborted".into(),
        ..end
    };
    store.ingest_hook(&folder, "cancelled", &cancelled).unwrap();
    assert_eq!(
        store.run(&workspace.id, &run.run_id).unwrap().status,
        "cancelled"
    );
    assert_eq!(store.events(&workspace.id, &run.run_id).unwrap().len(), 5);
    let other = store
        .create_workspace("Other workspace".into(), "Personal".into())
        .unwrap();
    assert!(store.events(&other.id, &run.run_id).is_err());
}

#[test]
fn staging_request_is_pinned_and_an_uncertain_dispatch_cannot_be_duplicated() {
    let dir = tempfile::tempdir().unwrap();
    let (store, workspace, project) = setup(dir.path());
    let path = dir.path().join("repo");
    let commit = init_repo(&path);
    let folder = add_folder(&store, &project, &path);
    let release = release::create(
        &store,
        &workspace.id,
        "Staging preview",
        vec![PinInput {
            folder_id: folder.id,
            commit: "HEAD".into(),
            ..PinInput::default()
        }],
        false,
    )
    .unwrap();
    let input = ci::StagingInput {
        provider: release::Provider::Supabase,
        target: "staging-db".into(),
        workflow: "owner/platform/stage.yml".into(),
        workflow_ref: "main".into(),
    };
    let request = ci::prepare(&store, &workspace.id, &release.id, &input).unwrap();
    let request = serde_json::to_value(request).unwrap();
    assert_eq!(
        request["endpoint"],
        "https://api.github.com/repos/owner/platform/actions/workflows/stage.yml/dispatches"
    );
    assert_eq!(request["body"]["inputs"]["vibeops_environment"], "staging");
    assert_eq!(request["body"]["inputs"]["vibeops_provider"], "supabase");
    let manifest: serde_json::Value = serde_json::from_str(
        request["body"]["inputs"]["vibeops_manifest"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(manifest["commits"][0]["commit"], commit);

    assert!(ci::dispatch(&store, &workspace.id, &release.id, input)
        .unwrap_err()
        .contains("Approve staging"));
    let pending = Dispatch {
        id: id(),
        provider: "supabase".into(),
        target: "staging-db".into(),
        workflow: "owner/platform/stage.yml".into(),
        workflow_ref: "main".into(),
        status: "submitting".into(),
        created_at: now(),
        detail: None,
        remote_run_id: None,
        remote_run: None,
        promote: false,
        staging: None,
        production: None,
    };
    let rejected = ci::submit(&store, &release.id, pending.clone(), || {
        ci::Outcome::Rejected(422)
    })
    .unwrap();
    assert_eq!(rejected.status, "rejected");
    let attempt = Dispatch {
        id: id(),
        ..pending.clone()
    };
    let unknown = ci::submit(&store, &release.id, attempt, || ci::Outcome::Unknown).unwrap();
    assert_eq!(unknown.status, "unknown");
    let duplicate = Dispatch {
        id: id(),
        ..pending
    };
    assert!(
        ci::submit(&store, &release.id, duplicate.clone(), || panic!(
            "duplicate was sent"
        ))
        .is_err()
    );
    let accepted = ci::submit(
        &store,
        &release.id,
        Dispatch {
            id: id(),
            target: "separate-staging-target".into(),
            ..duplicate
        },
        || ci::Outcome::Accepted(Some(3344)),
    )
    .unwrap();
    assert_eq!(accepted.remote_run_id, Some(3344));
    let remote = ci::refresh_run_with(
        &store,
        &workspace.id,
        &release.id,
        &accepted.id,
        |endpoint| {
            assert_eq!(
                endpoint,
                "https://api.github.com/repos/owner/platform/actions/runs/3344"
            );
            Ok(WorkflowRun {
                id: 3344,
                status: "completed".into(),
                conclusion: Some("success".into()),
                updated_at: "2026-12-02T13:06:00Z".into(),
            })
        },
    )
    .unwrap();
    let recent = ci::refresh_run_with(&store, &workspace.id, &release.id, &accepted.id, |_| {
        Ok(WorkflowRun {
            id: 3344,
            status: "queued".into(),
            conclusion: None,
            updated_at: "2026-12-02T13:05:00Z".into(),
        })
    })
    .unwrap();
    assert_eq!(
        recent.remote_run.unwrap().conclusion,
        remote.remote_run.unwrap().conclusion
    );
    assert!(ci::refresh_run_with(
        &store,
        "other-workspace",
        &release.id,
        &accepted.id,
        |_| panic!("cross-workspace remote lookup")
    )
    .is_err());
    assert_eq!(
        store.dispatches(&workspace.id, &release.id).unwrap().len(),
        3
    );
}

#[test]
fn acp_accepts_grouped_modes_and_requires_read_only_confirmation() {
    use serde_json::json;

    let mut session = acp::Session::new("/test/path".into(), "Review a test project".into());
    let mut wire = Vec::new();
    session.start(&mut wire).unwrap();
    session
        .accept(
            &mut wire,
            &json!({"jsonrpc":"2.0","id":0,"result":{"protocolVersion":1}}).to_string(),
        )
        .unwrap();

    wire.clear();
    session.accept(&mut wire, &json!({"jsonrpc":"2.0","id":1,"result":{
        "sessionId":"fixture",
        "configOptions":[{"type":"select","category":"mode","id":"session-mode","currentValue":"code",
            "options":[{"group":"explore","name":"Explore","options":[{"value":"ask","name":"Ask"}]}]}]
    }}).to_string()).unwrap();
    let mode: serde_json::Value = serde_json::from_slice(&wire).unwrap();
    assert_eq!(mode["method"], "session/set_config_option");
    assert_eq!(mode["params"]["value"], "ask");

    wire.clear();
    assert!(session
        .accept(
            &mut wire,
            &json!({"jsonrpc":"2.0","id":2,"result":{"configOptions":[]}}).to_string()
        )
        .is_err());
    assert!(
        wire.is_empty(),
        "sent a prompt without an acknowledged read-only mode"
    );

    session
        .accept(
            &mut wire,
            &json!({"jsonrpc":"2.0","id":2,"result":{"configOptions":[
                {"id":"session-mode","type":"select","currentValue":"ask"}
            ]}})
            .to_string(),
        )
        .unwrap();
    let prompt: serde_json::Value = serde_json::from_slice(&wire).unwrap();
    assert_eq!(prompt["method"], "session/prompt");
}
