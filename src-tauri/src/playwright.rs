use crate::{
    git,
    local_process::{find_program, local_command, Launch, Protocol},
    model::{error, Result, TestProfile},
};
use std::path::{Path, PathBuf};

pub fn prepare(data: &Path, cwd: &Path, profile: &TestProfile) -> Result<Launch> {
    let node = find_program(if cfg!(windows) { "node.exe" } else { "node" })
        .ok_or("Node.js is required. Install it and restart VibeOps.")?;
    let cli = installed_cli(cwd)?;
    let dir = tempfile::Builder::new()
        .prefix("playwright-")
        .tempdir_in(data)
        .map_err(error)?;
    let mut command = local_command(&node, cwd);
    command.arg(cli).args(["test", "--reporter=list,json"]).env(
        "PLAYWRIGHT_JSON_OUTPUT_FILE",
        dir.path().join("results.json"),
    );
    let config = profile.config.trim();
    if !config.is_empty() {
        let config_path = Path::new(config);
        if config_path.is_absolute() {
            return Err("The Playwright config must be relative to the run folder.".into());
        }
        let file = cwd
            .join(config_path)
            .canonicalize()
            .map_err(|cause| format!("Cannot open Playwright config: {cause}"))?;
        if !file.starts_with(cwd) || !file.is_file() {
            return Err("Choose a Playwright config file inside the run folder.".into());
        }
        command.arg("--config").arg(file);
    }
    if !profile.project.trim().is_empty() {
        let project = playwright_flag(profile.project.trim(), "Playwright project")?;
        command.arg(format!("--project={project}"));
    }
    if !profile.grep.trim().is_empty() {
        let grep = playwright_flag(profile.grep.trim(), "Playwright title filter")?;
        command.arg(format!("--grep={grep}"));
    }
    Ok(Launch {
        command,
        protocol: Protocol::Playwright,
        report_dir: Some(dir),
        acp: None,
        test_commit: git::clean_commit(cwd),
        test_profile: Some(profile.clone()),
    })
}

fn installed_cli(cwd: &Path) -> Result<PathBuf> {
    ["node_modules/@playwright/test/cli.js", "node_modules/playwright/cli.js"]
        .into_iter().map(|path| cwd.join(path)).find(|path| path.is_file())
        .ok_or_else(|| "Playwright is missing from this run folder. Install the project's local dependencies first.".into())
}

fn playwright_flag<'a>(value: &'a str, label: &str) -> Result<&'a str> {
    if value.starts_with('-') || value.contains('\0') {
        return Err(format!("{label} cannot start with '-' or contain a null byte."));
    }
    Ok(value)
}
