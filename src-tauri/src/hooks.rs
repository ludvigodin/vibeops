use crate::{
    local_process::find_program,
    model::{error, Result, RunChange},
    store::Store,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};

#[derive(Deserialize)]
pub struct HookEvent {
    pub session: String,
    pub event: String,
    pub reason: String,
}

pub fn configure(store: &Store, data: &Path, workspace_id: &str, folder_id: &str) -> Result<Value> {
    let folder = store.folder(workspace_id, folder_id)?;
    let python = find_program("python3").ok_or("Python 3 is required for Cursor hooks.")?;
    let inbox = data.join("cursor-hooks").join(&folder.id);
    fs::create_dir_all(&inbox).map_err(error)?;
    let script = data.join("cursor-hook.py");
    let mut temporary = tempfile::NamedTempFile::new_in(data).map_err(error)?;
    temporary
        .write_all(include_bytes!("../../scripts/cursor-hook.py"))
        .map_err(error)?;
    temporary.persist(&script).map_err(error)?;
    let command = format!(
        "{} {} {}",
        shell_arg(&python)?,
        shell_arg(&script)?,
        shell_arg(&inbox)?
    );
    store.enable_hook(&folder.id)?;
    Ok(json!({
        "version": 1,
        "hooks": {
            "sessionStart": [{"command": format!("{command} sessionStart")}],
            "sessionEnd": [{"command": format!("{command} sessionEnd")}],
            "beforeSubmitPrompt": [{"command": format!("{command} beforeSubmitPrompt")}],
            "postToolUse": [{"command": format!("{command} postToolUse")}],
            "stop": [{"command": format!("{command} stop")}],
        }
    }))
}

fn shell_arg(path: &Path) -> Result<String> {
    let text = path
        .to_str()
        .ok_or("Hook configuration requires UTF-8 paths.")?;
    Ok(format!("'{}'", text.replace('\'', "'\"'\"'")))
}

fn quarantine_hook(path: &Path, reason: &str) {
    eprintln!("Cursor hook rejected {}: {reason}", path.display());
    let Some(parent) = path.parent() else {
        let _ = fs::remove_file(path);
        return;
    };
    let quarantine = parent.join(".rejected");
    if fs::create_dir_all(&quarantine).is_err() {
        let _ = fs::remove_file(path);
        return;
    }
    let name = path
        .file_name()
        .map(|name| name.to_owned())
        .unwrap_or_else(|| std::ffi::OsString::from("hook.json"));
    let destination = quarantine.join(name);
    if fs::rename(path, &destination).is_err() {
        let _ = fs::remove_file(path);
    }
}

pub fn watch(
    store: Store,
    data: &Path,
    stopping: Arc<AtomicBool>,
    publish: impl Fn(RunChange) + Send + 'static,
) {
    let root = data.join("cursor-hooks");
    thread::spawn(move || {
        while !stopping.load(Ordering::Acquire) {
            match store.hook_folders() {
                Ok(folders) => {
                    for folder in folders {
                        if stopping.load(Ordering::Acquire) {
                            break;
                        }
                        let Ok(entries) = fs::read_dir(root.join(&folder.id)) else {
                            continue;
                        };
                        let mut paths: Vec<_> = entries
                            .flatten()
                            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
                            .map(|entry| entry.path())
                            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
                            .collect();
                        paths.sort_unstable();
                        for path in paths.into_iter().take(250) {
                            let Some(receipt) = path.file_stem().and_then(|part| part.to_str())
                            else {
                                quarantine_hook(&path, "invalid receipt name");
                                continue;
                            };
                            let Ok(file) = fs::File::open(&path) else {
                                continue;
                            };
                            let parsed = serde_json::from_reader::<_, HookEvent>(file.take(4096));
                            match parsed {
                                Ok(event) => match store.ingest_hook(&folder, receipt, &event) {
                                    Ok(Some(change)) => {
                                        publish(RunChange {
                                            event: None,
                                            workspace_id: change.workspace_id.clone(),
                                            run_id: change.run_id.clone(),
                                        });
                                        publish(change);
                                        let _ = fs::remove_file(&path);
                                    }
                                    Ok(None) => {
                                        let _ = fs::remove_file(&path);
                                    }
                                    Err(cause) => {
                                        quarantine_hook(&path, &format!("ingest failed: {cause}"));
                                    }
                                },
                                Err(cause) => {
                                    quarantine_hook(&path, &format!("invalid JSON: {cause}"));
                                }
                            }
                        }
                    }
                }
                Err(cause) => eprintln!("Could not list Cursor hook folders: {cause}"),
            }
            thread::sleep(Duration::from_millis(650));
        }
    });
}
