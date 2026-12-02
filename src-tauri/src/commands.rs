use crate::{
    git, hooks,
    local_process::ProcessManager,
    model::*,
    playwright, providers, release,
    store::{Snapshot, Store},
};
use serde::Deserialize;
use std::{
    fs,
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc},
};
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_dialog::DialogExt;

pub struct AppState {
    pub store: Store,
    pub data: PathBuf,
    pub processes: ProcessManager,
    pub stopping: Arc<AtomicBool>,
    _lock: fs::File,
}

impl AppState {
    pub fn open(data: PathBuf) -> std::io::Result<Self> {
        let lock = crate::acquire_data_lock(&data)?;
        let data = data.canonicalize()?;
        let store = Store::open(&data.join("vibeops.sqlite3")).map_err(std::io::Error::other)?;
        Ok(Self {
            store,
            data,
            processes: ProcessManager::default(),
            stopping: Arc::default(),
            _lock: lock,
        })
    }
}

#[tauri::command]
pub fn snapshot(state: State<AppState>) -> Result<Snapshot> {
    state.store.snapshot()
}

#[tauri::command]
pub fn create_workspace(state: State<AppState>, name: String, kind: String) -> Result<Workspace> {
    state.store.create_workspace(name, kind)
}

#[tauri::command]
pub fn rename_workspace(
    state: State<AppState>,
    workspace_id: String,
    name: String,
    kind: String,
) -> Result<Workspace> {
    state.store.rename_workspace(workspace_id, name, kind)
}

#[tauri::command]
pub fn create_project(
    state: State<AppState>,
    workspace_id: String,
    name: String,
) -> Result<Project> {
    state.store.create_project(workspace_id, name)
}

#[tauri::command]
pub fn rename_project(
    state: State<AppState>,
    workspace_id: String,
    project_id: String,
    name: String,
) -> Result<Project> {
    state.store.rename_project(workspace_id, project_id, name)
}

#[tauri::command]
pub async fn register_folder(
    state: State<'_, AppState>,
    workspace_id: String,
    project_id: String,
    path: String,
    name: String,
) -> Result<Folder> {
    let store = state.store.clone();
    blocking(move || register_folder_into(&store, workspace_id, project_id, path, name)).await
}

#[tauri::command]
pub async fn open_folder(
    state: State<'_, AppState>,
    workspace_id: String,
    path: String,
) -> Result<Folder> {
    let store = state.store.clone();
    blocking(move || {
        let (resolved, is_git) = git::register_path(&path)?;
        let folder_name = resolved
            .file_name()
            .and_then(|part| part.to_str())
            .unwrap_or("Folder");
        let path = resolved
            .to_str()
            .ok_or("Folder path is not valid UTF-8.")?
            .to_owned();
        if store.folder_path_taken(&workspace_id, &path)? {
            return Err("This folder is already registered in the workspace.".into());
        }
        let project = store.create_project_named(&workspace_id, folder_name)?;
        store.add_folder(Folder {
            id: id(),
            workspace_id,
            project_id: project.id,
            name: required(folder_name, "Folder name", 150)?,
            path,
            is_git,
        })
    })
    .await
}

fn register_folder_into(
    store: &Store,
    workspace_id: String,
    project_id: String,
    path: String,
    name: String,
) -> Result<Folder> {
    let (path, is_git) = git::register_path(&path)?;
    let default_name = path
        .file_name()
        .and_then(|part| part.to_str())
        .unwrap_or("Folder");
    let name = required(
        if name.trim().is_empty() {
            default_name
        } else {
            &name
        },
        "Folder name",
        150,
    )?;
    let path = path
        .to_str()
        .ok_or("Folder path is not valid UTF-8.")?
        .into();
    store.add_folder(Folder {
        id: id(),
        workspace_id,
        project_id,
        name,
        path,
        is_git,
    })
}

#[tauri::command]
pub async fn rescan_folders(
    state: State<'_, AppState>,
    workspace_id: String,
) -> Result<Vec<Folder>> {
    let store = state.store.clone();
    blocking(move || {
        let folders = store.workspace_folders(&workspace_id)?;
        let mut updated = Vec::with_capacity(folders.len());
        for folder in folders {
            let (_, is_git) = git::register_path(&folder.path)?;
            updated.push(if is_git == folder.is_git {
                folder
            } else {
                store.set_folder_is_git(&workspace_id, &folder.id, is_git)?
            });
        }
        Ok(updated)
    })
    .await
}

#[tauri::command]
pub async fn git_status(
    state: State<'_, AppState>,
    workspace_id: String,
    folder_id: String,
    worktree_id: Option<String>,
) -> Result<git::GitStatus> {
    let (store, data) = (state.store.clone(), state.data.clone());
    blocking(move || {
        git::status(&git_path(
            &store,
            &data,
            &workspace_id,
            &folder_id,
            worktree_id.as_deref(),
        )?)
    })
    .await
}

#[tauri::command]
pub async fn git_diff(
    state: State<'_, AppState>,
    workspace_id: String,
    folder_id: String,
    mode: String,
    base: String,
    incoming: String,
    worktree_id: Option<String>,
) -> Result<git::GitText> {
    let (store, data) = (state.store.clone(), state.data.clone());
    blocking(move || {
        let path = git_path(
            &store,
            &data,
            &workspace_id,
            &folder_id,
            worktree_id.as_deref(),
        )?;
        git::diff(&path, &mode, &base, &incoming)
    })
    .await
}

fn git_path(
    store: &Store,
    data: &std::path::Path,
    workspace_id: &str,
    folder_id: &str,
    worktree_id: Option<&str>,
) -> Result<PathBuf> {
    let folder = store.folder(workspace_id, folder_id)?;
    if let Some(worktree_id) = worktree_id {
        let tree = store.worktree(&folder.id, worktree_id)?;
        git::checkout_path(data, &folder, &tree)
    } else {
        git::repo_path(&folder)
    }
}

#[tauri::command]
pub async fn git_fetch(
    state: State<'_, AppState>,
    workspace_id: String,
    folder_id: String,
    remote: String,
) -> Result<()> {
    let folder = state.store.folder(&workspace_id, &folder_id)?;
    blocking(move || git::fetch(&git::repo_path(&folder)?, &remote)).await
}

#[tauri::command]
pub async fn git_merge_preview(
    state: State<'_, AppState>,
    workspace_id: String,
    folder_id: String,
    base: String,
    incoming: String,
    worktree_id: Option<String>,
) -> Result<git::MergePreview> {
    let (store, data) = (state.store.clone(), state.data.clone());
    blocking(move || {
        let path = git_path(
            &store,
            &data,
            &workspace_id,
            &folder_id,
            worktree_id.as_deref(),
        )?;
        git::merge_preview(&path, &base, &incoming)
    })
    .await
}

#[tauri::command]
pub async fn create_worktree(
    state: State<'_, AppState>,
    workspace_id: String,
    folder_id: String,
    reference: String,
) -> Result<Worktree> {
    let folder = state.store.folder(&workspace_id, &folder_id)?;
    let (store, data) = (state.store.clone(), state.data.clone());
    blocking(move || git::make_worktree(&store, &data, &folder, &reference)).await
}

#[tauri::command]
pub async fn remove_worktree(
    state: State<'_, AppState>,
    workspace_id: String,
    folder_id: String,
    worktree_id: String,
    confirmed: bool,
) -> Result<()> {
    if !confirmed {
        return Err("Confirm removing the selected worktree.".into());
    }
    let folder = state.store.folder(&workspace_id, &folder_id)?;
    let item = state.store.worktree(&folder.id, &worktree_id)?;
    let (store, data) = (state.store.clone(), state.data.clone());
    blocking(move || git::remove_worktree(&store, &data, &folder, &item)).await
}

#[tauri::command]
pub async fn git_history(
    state: State<'_, AppState>,
    workspace_id: String,
    folder_id: String,
    worktree_id: Option<String>,
    reference: String,
) -> Result<git::GitText> {
    let (store, data) = (state.store.clone(), state.data.clone());
    blocking(move || git::history(
        &git_path(&store, &data, &workspace_id, &folder_id, worktree_id.as_deref())?, &reference,
    )).await
}

#[tauri::command]
pub async fn git_switch_branch(
    state: State<'_, AppState>,
    workspace_id: String,
    folder_id: String,
    branch: String,
    create_from: Option<String>,
) -> Result<()> {
    let folder = state.store.folder(&workspace_id, &folder_id)?;
    blocking(move || git::switch_branch(&git::repo_path(&folder)?, &branch, create_from.as_deref())).await
}

#[tauri::command]
pub async fn git_pull(
    state: State<'_, AppState>,
    workspace_id: String,
    folder_id: String,
) -> Result<()> {
    let folder = state.store.folder(&workspace_id, &folder_id)?;
    blocking(move || git::pull_fast_forward(&git::repo_path(&folder)?)).await
}

#[tauri::command]
pub async fn git_review_push(
    state: State<'_, AppState>,
    workspace_id: String,
    folder_id: String,
    remote: String,
    branch: String,
) -> Result<git::PushReview> {
    let folder = state.store.folder(&workspace_id, &folder_id)?;
    blocking(move || git::push_review(&git::repo_path(&folder)?, &remote, &branch)).await
}

#[tauri::command]
pub async fn git_push(
    state: State<'_, AppState>,
    workspace_id: String,
    folder_id: String,
    review: git::PushReview,
    confirmed: bool,
) -> Result<()> {
    if !confirmed {
        return Err("Confirm the exact push destination and commit.".into());
    }
    let folder = state.store.folder(&workspace_id, &folder_id)?;
    blocking(move || git::push(&git::repo_path(&folder)?, &review)).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryInput {
    id: Option<String>,
    title: String,
    markdown: String,
    status: String,
    #[serde(flatten)]
    details: TaskDetails,
}

#[tauri::command]
pub fn save_plan(
    state: State<AppState>,
    workspace_id: String,
    entry: EntryInput,
) -> Result<String> {
    state.store.save_plan(
        &workspace_id,
        entry.id,
        entry.title,
        entry.markdown,
        entry.status,
    )
}

#[tauri::command]
pub fn save_task(
    state: State<AppState>,
    workspace_id: String,
    plan_id: String,
    entry: EntryInput,
) -> Result<String> {
    state.store.save_task(
        &workspace_id,
        &plan_id,
        entry.id,
        [entry.title, entry.markdown, entry.status],
        entry.details,
    )
}

#[tauri::command]
pub async fn agent_capabilities(state: State<'_, AppState>) -> Result<Vec<providers::Capability>> {
    let data = state.data.clone();
    blocking(move || Ok(providers::capabilities(&data))).await
}

#[tauri::command]
pub fn cursor_hook_setup(
    state: State<AppState>,
    workspace_id: String,
    folder_id: String,
) -> Result<serde_json::Value> {
    hooks::configure(&state.store, &state.data, &workspace_id, &folder_id)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInput {
    folder_id: String,
    provider: String,
    transport: String,
    title: String,
    prompt: String,
    reference: String,
    task_id: Option<String>,
}

#[tauri::command]
pub async fn start_agent(
    app: AppHandle,
    state: State<'_, AppState>,
    workspace_id: String,
    input: AgentInput,
) -> Result<Run> {
    let (store, data, manager) = (
        state.store.clone(),
        state.data.clone(),
        state.processes.clone(),
    );
    blocking(move || {
        let folder = store.folder(&workspace_id, &input.folder_id)?;
        let title = required(&input.title, "Session name", 150)?;
        let mut prompt = required(&input.prompt, "Agent prompt", 32_000)?;
        if let Some(task_id) = &input.task_id {
            let task = store.task_for_launch(&workspace_id, task_id)?;
            if task.details.assigned_provider.as_ref().is_some_and(|provider| *provider != input.provider) {
                return Err("Select the provider assigned to this task.".into());
            }
            if task.details.assigned_folder_id.as_ref().is_some_and(|folder| *folder != input.folder_id) {
                return Err("Select the folder assigned to this task.".into());
            }
            prompt.push_str(&format!(
                "\n\nLinked task: {}\n{}",
                task.title, task.markdown
            ));
            if !task.details.acceptance.is_empty() {
                prompt.push_str(&format!("\n\nAcceptance criteria:\n{}", task.details.acceptance));
            }
            required(&prompt, "Combined prompt and task", 32_000)?;
        }
        let adapter = providers::Adapter::from_id(&input.provider)?;
        let (executable, acp_args) = match input.transport.as_str() {
            "cli" => (adapter.checked(&data)?.1, None),
            "acp" => {
                let (executable, args) = adapter
                    .acp_command(&data)
                    .ok_or("An ACP executable is not available for this provider.")?;
                (executable, Some(args))
            }
            _ => return Err("Select a supported agent transport.".into()),
        };
        let worktree = if folder.is_git {
            Some(git::make_worktree(
                &store,
                &data,
                &folder,
                &input.reference,
            )?)
        } else {
            None
        };
        let cwd = worktree
            .as_ref()
            .map(|tree| PathBuf::from(&tree.path))
            .map_or_else(|| git::folder_path(&folder), Ok)?;
        let launch = if let Some(args) = acp_args {
            providers::Adapter::build_acp(&executable, args, &cwd, prompt)?
        } else {
            adapter.build(&executable, &cwd, &prompt)?
        };
        let run = Run {
            id: id(),
            workspace_id,
            folder_id: folder.id,
            task_id: input.task_id,
            worktree_id: worktree.map(|tree| tree.id),
            kind: "agent".into(),
            provider: if input.transport == "acp" {
                format!("{} · ACP", input.provider)
            } else {
                input.provider
            },
            title,
            cwd: cwd.to_string_lossy().into_owned(),
            status: "running".into(),
            started_at: now(),
            finished_at: None,
            exit_code: None,
            report: None,
        };
        manager.start(
            store,
            run,
            launch,
            Arc::new(move |change| {
                let _ = app.emit("run-change", change);
            }),
        )
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileInput {
    id: Option<String>,
    folder_id: String,
    name: String,
    config: String,
    project: String,
    grep: String,
}

#[tauri::command]
pub fn save_profile(
    state: State<AppState>,
    workspace_id: String,
    input: ProfileInput,
) -> Result<String> {
    state.store.save_profile(
        &workspace_id,
        &input.folder_id,
        input.id,
        [input.name, input.config, input.project, input.grep],
    )
}

#[tauri::command]
pub async fn start_test(
    app: AppHandle,
    state: State<'_, AppState>,
    workspace_id: String,
    profile_id: String,
    worktree_id: Option<String>,
) -> Result<Run> {
    let (store, data, manager) = (
        state.store.clone(),
        state.data.clone(),
        state.processes.clone(),
    );
    blocking(move || {
        let profile = store.profile(&workspace_id, &profile_id)?;
        let folder = store.folder(&workspace_id, &profile.folder_id)?;
        let cwd = if let Some(worktree_id) = &worktree_id {
            let worktree = store.worktree(&folder.id, worktree_id)?;
            git::checkout_path(&data, &folder, &worktree)?
        } else {
            git::folder_path(&folder)?
        };
        let launch = playwright::prepare(&data, &cwd, &profile)?;
        let run = Run {
            id: id(),
            workspace_id,
            folder_id: folder.id,
            task_id: None,
            worktree_id,
            kind: "test".into(),
            provider: "playwright".into(),
            title: profile.name,
            cwd: cwd.to_string_lossy().into_owned(),
            status: "running".into(),
            started_at: now(),
            finished_at: None,
            exit_code: None,
            report: None,
        };
        manager.start(
            store,
            run,
            launch,
            Arc::new(move |change| {
                let _ = app.emit("run-change", change);
            }),
        )
    })
    .await
}

#[tauri::command]
pub async fn export_test_report(
    app: AppHandle,
    state: State<'_, AppState>,
    workspace_id: String,
    run_id: String,
) -> Result<bool> {
    let run = state.store.run(&workspace_id, &run_id)?;
    if run.kind != "test" || !run.report.as_ref().is_some_and(|report| report["reportSaved"] == true) {
        return Err("This run has no saved Playwright report.".into());
    }
    let path = state.data.join("reports").join(format!("{}.json", run.id));
    blocking(move || {
        let Some(destination) = app.dialog().file().set_file_name("playwright-report.json")
            .add_filter("JSON report", &["json"]).blocking_save_file()
        else { return Ok(false); };
        let destination = destination.into_path().map_err(error)?;
        let parent = destination.parent().ok_or("Choose a destination folder.")?;
        let mut file = tempfile::NamedTempFile::new_in(parent).map_err(error)?;
        crate::local_process::copy_report(&path, &mut file)?;
        file.persist_noclobber(destination).map_err(|cause| format!("Could not save report: {cause}"))?;
        Ok(true)
    }).await
}

#[tauri::command]
pub fn run_events(
    state: State<AppState>,
    workspace_id: String,
    run_id: String,
) -> Result<Vec<RunEvent>> {
    state.store.events(&workspace_id, &run_id)
}

#[tauri::command]
pub fn cancel_run(state: State<AppState>, workspace_id: String, run_id: String) -> Result<()> {
    if state.store.run(&workspace_id, &run_id)?.status == "running" {
        state.processes.cancel(&run_id)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn create_release(
    state: State<'_, AppState>,
    workspace_id: String,
    name: String,
    pins: Vec<PinInput>,
    require_tests: bool,
) -> Result<Release> {
    let store = state.store.clone();
    blocking(move || release::create(&store, &workspace_id, &name, pins, require_tests)).await
}

#[tauri::command]
pub fn release_readiness(
    state: State<AppState>,
    workspace_id: String,
    release_id: String,
) -> Result<Vec<Pin>> {
    let release = state.store.release(&workspace_id, &release_id)?;
    state.store.unverified_pins(&release)
}

#[tauri::command]
pub async fn approve_release(
    state: State<'_, AppState>,
    workspace_id: String,
    release_id: String,
    step: String,
    confirmed: bool,
) -> Result<()> {
    if !confirmed {
        return Err("Confirm the release step before saving it.".into());
    }
    let store = state.store.clone();
    blocking(move || release::approve(&store, &workspace_id, &release_id, &step)).await
}

#[tauri::command]
pub fn release_events(
    state: State<AppState>,
    workspace_id: String,
    release_id: String,
) -> Result<Vec<ReleaseEvent>> {
    state.store.release_events(&workspace_id, &release_id)
}

#[tauri::command]
pub fn ci_preview(
    state: State<AppState>,
    workspace_id: String,
    release_id: String,
    provider: release::Provider,
    environment: release::Environment,
    target: String,
) -> Result<release::CiPreview> {
    provider.preview(
        state.store.release(&workspace_id, &release_id)?,
        environment,
        &target,
    )
}

#[tauri::command]
pub fn ci_workflow_preview(
    state: State<AppState>,
    workspace_id: String,
    release_id: String,
    input: crate::ci::StagingInput,
) -> Result<crate::ci::WorkflowRequest> {
    crate::ci::prepare(&state.store, &workspace_id, &release_id, &input)
}

#[tauri::command]
pub fn ci_dispatches(
    state: State<AppState>,
    workspace_id: String,
    release_id: String,
) -> Result<Vec<Dispatch>> {
    state.store.dispatches(&workspace_id, &release_id)
}

#[tauri::command]
pub async fn refresh_staging_run(
    state: State<'_, AppState>,
    workspace_id: String,
    release_id: String,
    dispatch_id: String,
) -> Result<Dispatch> {
    let store = state.store.clone();
    blocking(move || {
        crate::ci::refresh_workflow_run(&store, &workspace_id, &release_id, &dispatch_id)
    })
    .await
}

#[tauri::command]
pub async fn dispatch_staging(
    state: State<'_, AppState>,
    workspace_id: String,
    release_id: String,
    input: crate::ci::StagingInput,
    confirmed: bool,
) -> Result<Dispatch> {
    if !confirmed {
        return Err("Confirm the exact staging workflow before sending it.".into());
    }
    let store = state.store.clone();
    blocking(move || crate::ci::dispatch(&store, &workspace_id, &release_id, input)).await
}

#[tauri::command]
pub async fn update_secret(
    state: State<'_, AppState>,
    workspace_id: String,
    provider: release::Provider,
    environment: release::Environment,
    secret: Option<String>,
) -> Result<()> {
    state.store.workspace(&workspace_id)?;
    blocking(move || release::update_secret(&workspace_id, provider, environment, secret)).await
}

async fn blocking<T: Send + 'static>(
    action: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tauri::async_runtime::spawn_blocking(action)
        .await
        .map_err(error)?
}
