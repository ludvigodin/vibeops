#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod acp;
mod ci;
mod commands;
mod git;
mod hooks;
mod local_process;
mod model;
mod playwright;
mod providers;
mod release;
mod store;

use commands::AppState;
use std::{fs, path::PathBuf, sync::atomic::Ordering};
use tauri::{Emitter, Manager, RunEvent};

fn main() {
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let data = app.path().app_local_data_dir()?;
            let state = AppState::open(data)?;
            let handle = app.handle().clone();
            hooks::watch(
                state.store.clone(),
                &state.data,
                state.stopping.clone(),
                move |event| {
                    let _ = handle.emit("run-change", event);
                },
            );
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::snapshot,
            commands::create_workspace,
            commands::rename_workspace,
            commands::create_project,
            commands::rename_project,
            commands::register_folder,
            commands::open_folder,
            commands::rescan_folders,
            commands::git_status,
            commands::git_diff,
            commands::git_fetch,
            commands::git_merge_preview,
            commands::create_worktree,
            commands::remove_worktree,
            commands::git_history,
            commands::git_switch_branch,
            commands::git_pull,
            commands::git_review_push,
            commands::git_push,
            commands::save_plan,
            commands::save_task,
            commands::agent_capabilities,
            commands::cursor_hook_setup,
            commands::start_agent,
            commands::save_profile,
            commands::start_test,
            commands::run_events,
            commands::cancel_run,
            commands::create_release,
            commands::approve_release,
            commands::release_readiness,
            commands::ci_preview,
            commands::ci_workflow_preview,
            commands::ci_dispatches,
            commands::refresh_staging_run,
            commands::dispatch_staging,
            commands::update_secret,
        ])
        .build(tauri::generate_context!());
    match result {
        Ok(app) => app.run(|app, event| {
            if matches!(event, RunEvent::Exit) {
                let state = app.state::<AppState>();
                state.stopping.store(true, Ordering::Release);
                state.processes.shutdown();
            }
        }),
        Err(cause) => {
            eprintln!("VibeOps could not start: {cause}");
            std::process::exit(1);
        }
    }
}

fn acquire_data_lock(data: &PathBuf) -> std::io::Result<fs::File> {
    fs::create_dir_all(data)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(data.join("vibeops.lock"))?;
    file.try_lock().map_err(|cause| std::io::Error::other(format!(
        "Cannot lock VibeOps data directory. Close the other VibeOps session if one is running. {cause}"
    )))?;
    Ok(file)
}

#[cfg(test)]
mod tests;
