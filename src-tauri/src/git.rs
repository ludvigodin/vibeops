use crate::{
    model::{error, id, now, required, Folder, Result, Worktree},
    store::Store,
};
use serde::Serialize;
use std::{
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const GIT_OUTPUT_LIMIT: usize = 2 * 1024 * 1024;
const DIFF_LIMIT: usize = 256 * 1024;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatus {
    pub branch: String,
    pub commit: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub changes: Vec<Change>,
    pub branches: Vec<String>,
    pub remotes: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub path: String,
    pub code: String,
    pub original_path: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitText {
    pub text: String,
    pub truncated: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergePreview {
    pub base: String,
    pub incoming: String,
    pub clean: bool,
    pub text: String,
}

struct GitOutput {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    truncated: bool,
}

pub fn register_path(path: &str) -> Result<(PathBuf, bool)> {
    let path = Path::new(path);
    if !path.is_absolute() {
        return Err("Choose a folder or enter an absolute path.".into());
    }
    let root = fs::canonicalize(path).map_err(|cause| format!("Cannot open folder: {cause}"))?;
    if !root.is_dir() {
        return Err("The selected path is not a directory.".into());
    }
    let output = git(&root, &["rev-parse", "--show-toplevel"], GIT_OUTPUT_LIMIT)?;
    if output.status.success() {
        let path = output_path(&output)?;
        return Ok((
            root.clone(),
            fs::canonicalize(path).is_ok_and(|git_root| git_root == root),
        ));
    }
    if root.join(".git").exists() {
        return Err(git_error(&output));
    }
    Ok((root, false))
}

pub fn folder_path(folder: &Folder) -> Result<PathBuf> {
    let expected = PathBuf::from(&folder.path);
    let path = fs::canonicalize(&expected)
        .map_err(|cause| format!("Registered folder is unavailable: {cause}"))?;
    if path != expected || !path.is_dir() {
        return Err(
            "The registered folder has changed. Register its current location before continuing."
                .into(),
        );
    }
    Ok(path)
}

pub fn repo_path(folder: &Folder) -> Result<PathBuf> {
    if !folder.is_git {
        return Err("This folder is registered as an ordinary directory.".into());
    }
    let path = folder_path(folder)?;
    let (_, is_git) = register_path(&folder.path)?;
    if !is_git {
        return Err("The registered directory is no longer the root of a Git working tree.".into());
    }
    Ok(path)
}

pub fn checkout_path(data: &Path, folder: &Folder, worktree: &Worktree) -> Result<PathBuf> {
    let source = repo_path(folder)?;
    let checkout = data
        .join("worktrees")
        .join(&folder.workspace_id)
        .join(&worktree.id);
    if worktree.folder_id != folder.id || checkout != Path::new(&worktree.path) {
        return Err("Worktree does not belong to this registered repository.".into());
    }
    let resolved = checkout
        .canonicalize()
        .map_err(|cause| format!("Worktree is unavailable: {cause}"))?;
    if resolved != checkout
        || !register_path(&worktree.path)?.1
        || common_dir(&source)? != common_dir(&checkout)?
    {
        return Err("The checkout is no longer a worktree of this repository.".into());
    }
    let output = checked(git(
        &source,
        &["worktree", "list", "--porcelain", "-z"],
        GIT_OUTPUT_LIMIT,
    )?)?;
    let field = format!("worktree {}", worktree.path);
    if output.truncated
        || !output
            .stdout
            .split(|byte| *byte == 0)
            .any(|line| line == field.as_bytes())
    {
        return Err("The checkout is no longer registered in Git's worktree list.".into());
    }
    Ok(checkout)
}

fn common_dir(path: &Path) -> Result<PathBuf> {
    let output = checked(git(
        path,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        GIT_OUTPUT_LIMIT,
    )?)?;
    fs::canonicalize(output_path(&output)?).map_err(error)
}

fn output_path(output: &GitOutput) -> Result<&str> {
    if output.truncated {
        return Err("Git returned a path too long to display.".into());
    }
    let path =
        str::from_utf8(&output.stdout).map_err(|_| "Git repository path is not valid UTF-8.")?;
    Ok(path.strip_suffix('\n').unwrap_or(path))
}

fn git(path: &Path, args: &[&str], limit: usize) -> Result<GitOutput> {
    git_with_timeout(path, args, limit, Duration::from_secs(30))
}

fn git_with_timeout(
    path: &Path,
    args: &[&str],
    limit: usize,
    timeout: Duration,
) -> Result<GitOutput> {
    let executable = crate::local_process::find_program("git")
        .ok_or("Git was not found. Install Git and restart VibeOps.")?;
    let mut command = Command::new(executable);
    for (name, _) in env::vars_os().filter(|(name, _)| name.to_string_lossy().starts_with("GIT_")) {
        command.env_remove(name);
    }
    crate::local_process::own_process_group(&mut command);
    let mut child = command
        .current_dir(path)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .args([
            "--no-pager",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "protocol.ext.allow=never",
        ])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|cause| format!("Could not start Git: {cause}"))?;
    let stdout = child.stdout.take().ok_or("Git stdout is unavailable.")?;
    let stderr = child.stderr.take().ok_or("Git stderr is unavailable.")?;
    let stdout = read_git_output(stdout, limit);
    let stderr = read_git_output(stderr, 32 * 1024);
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            result => {
                crate::local_process::terminate(&mut child);
                let _ = child.wait();
                return Err(result.err().map_or_else(
                    || format!("Git timed out after {} seconds.", timeout.as_secs()),
                    error,
                ));
            }
        }
    };
    let (stdout, truncated) = stdout
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|_| "Could not finish reading Git output.")?
        .map_err(error)?;
    let (stderr, _) = stderr
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|_| "Could not finish reading Git errors.")?
        .map_err(error)?;
    Ok(GitOutput {
        status,
        stdout,
        stderr,
        truncated,
    })
}

fn read_git_output(
    reader: impl Read + Send + 'static,
    limit: usize,
) -> mpsc::Receiver<io::Result<(Vec<u8>, bool)>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let _ = sender.send(read_capped(reader, limit));
    });
    receiver
}

fn read_capped(mut reader: impl Read, limit: usize) -> io::Result<(Vec<u8>, bool)> {
    let mut data = Vec::new();
    reader
        .by_ref()
        .take(limit as u64 + 1)
        .read_to_end(&mut data)?;
    let truncated = data.len() > limit;
    data.truncate(limit);
    io::copy(&mut reader, &mut io::sink())?;
    Ok((data, truncated))
}

fn git_error(output: &GitOutput) -> String {
    let detail = String::from_utf8_lossy(&output.stderr);
    format!(
        "Git exited with {}. {}",
        output.status.code().unwrap_or(-1),
        detail.trim()
    )
}

fn checked(output: GitOutput) -> Result<GitOutput> {
    if !output.status.success() {
        return Err(git_error(&output));
    }
    Ok(output)
}

fn lines(path: &Path, args: &[&str]) -> Result<Vec<String>> {
    let output = checked(git(path, args, GIT_OUTPUT_LIMIT)?)?;
    if output.truncated {
        return Err("Git returned too many entries to display.".into());
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

pub fn clean_commit(path: &Path) -> Option<String> {
    let (_, is_git) = register_path(path.to_str()?).ok()?;
    if !is_git {
        return None;
    }
    let status = checked(
        git(
            path,
            &[
                "status",
                "--porcelain=v2",
                "--branch",
                "-z",
                "--untracked-files=normal",
            ],
            GIT_OUTPUT_LIMIT,
        )
        .ok()?,
    )
    .ok()?;
    if status.truncated {
        return None;
    }
    let status = parse_status(&status.stdout);
    if status.changes.is_empty() {
        status.commit
    } else {
        None
    }
}

pub fn status(path: &Path) -> Result<GitStatus> {
    let output = checked(git(
        path,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            "--untracked-files=normal",
        ],
        GIT_OUTPUT_LIMIT,
    )?)?;
    if output.truncated {
        return Err("Too many working tree changes to display.".into());
    }
    let mut status = parse_status(&output.stdout);
    status.branches = lines(
        path,
        &[
            "for-each-ref",
            "--sort=refname",
            "--format=%(refname:short)",
            "refs/heads",
            "refs/remotes",
        ],
    )?;
    status.remotes = lines(path, &["remote"])?;
    Ok(status)
}

fn parse_status(bytes: &[u8]) -> GitStatus {
    let text = String::from_utf8_lossy(bytes);
    let mut fields = text.split('\0').filter(|field| !field.is_empty());
    let mut result = GitStatus {
        branch: String::new(),
        commit: None,
        upstream: None,
        ahead: 0,
        behind: 0,
        changes: Vec::new(),
        branches: Vec::new(),
        remotes: Vec::new(),
    };
    while let Some(field) = fields.next() {
        if let Some(value) = field.strip_prefix("# branch.head ") {
            result.branch = value.to_owned();
        } else if let Some(value) = field.strip_prefix("# branch.oid ") {
            result.commit = (value != "(initial)").then(|| value.to_owned());
        } else if let Some(value) = field.strip_prefix("# branch.upstream ") {
            result.upstream = Some(value.to_owned());
        } else if let Some(value) = field.strip_prefix("# branch.ab ") {
            if let Some((ahead, behind)) = value.split_once(' ') {
                result.ahead = ahead.trim_start_matches('+').parse().unwrap_or(0);
                result.behind = behind.trim_start_matches('-').parse().unwrap_or(0);
            }
        } else {
            let count = match field.as_bytes()[0] {
                b'1' => 9,
                b'2' => 10,
                b'u' => 11,
                b'?' => 2,
                _ => continue,
            };
            let mut pieces = field.splitn(count, ' ');
            let code = if count == 2 {
                "??"
            } else {
                pieces.nth(1).unwrap_or_default()
            };
            if let Some(path) = pieces.last() {
                result.changes.push(Change {
                    path: path.into(),
                    code: code.into(),
                    original_path: if count == 10 {
                        fields.next().map(str::to_owned)
                    } else {
                        None
                    },
                });
            }
        }
    }
    result
}

pub fn resolve(path: &Path, reference: &str) -> Result<String> {
    let reference = required(reference, "Git reference", 512)?;
    let commit = format!("{reference}^{{commit}}");
    let output = git(
        path,
        &["rev-parse", "--verify", "--end-of-options", &commit],
        1024,
    )?;
    let oid = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if !output.status.success()
        || !matches!(oid.len(), 40 | 64)
        || !oid.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(format!(
            "Could not resolve {reference} to a local commit. Check the branch or fetch first."
        ));
    }
    Ok(oid)
}

pub fn diff(path: &Path, mode: &str, base: &str, incoming: &str) -> Result<GitText> {
    let mut args = vec!["diff", "--no-ext-diff", "--no-textconv", "--no-color"];
    let revisions = match mode {
        "working" => Vec::new(),
        "staged" => vec!["--cached".to_owned()],
        "compare" => vec![resolve(path, base)?, resolve(path, incoming)?],
        _ => return Err("Select a valid diff mode.".into()),
    };
    args.extend(revisions.iter().map(String::as_str));
    args.push("--");
    let output = checked(git(path, &args, DIFF_LIMIT)?)?;
    Ok(GitText {
        text: String::from_utf8_lossy(&output.stdout).into_owned(),
        truncated: output.truncated,
    })
}

fn configured_remote(path: &Path, remote: &str) -> Result<()> {
    if remote.starts_with('-') || !lines(path, &["remote"])?.iter().any(|name| name == remote) {
        return Err("Select a configured Git remote.".into());
    }
    let ref_check = format!("refs/remotes/{remote}/probe");
    checked(git(path, &["check-ref-format", &ref_check], 1024)?)?;
    Ok(())
}

pub fn history(path: &Path, reference: &str) -> Result<GitText> {
    let commit = resolve(path, reference)?;
    let output = checked(git(path, &[
        "log", "-50", "--no-color", "--no-show-signature", "--date=short",
        "--format=%h  %ad  %s  (%an)", &commit, "--",
    ], DIFF_LIMIT)?)?;
    Ok(GitText {
        text: String::from_utf8_lossy(&output.stdout).into_owned(),
        truncated: output.truncated,
    })
}

fn branch_ref(path: &Path, branch: &str) -> Result<String> {
    let branch = required(branch, "Branch name", 240)?;
    if branch.starts_with('-') {
        return Err("Branch names cannot start with a dash.".into());
    }
    let reference = format!("refs/heads/{branch}");
    checked(git(path, &["check-ref-format", &reference], 1024)?)?;
    Ok(reference)
}

pub fn switch_branch(path: &Path, branch: &str, create_from: Option<&str>) -> Result<()> {
    let reference = branch_ref(path, branch)?;
    let branch = reference.strip_prefix("refs/heads/").unwrap();
    if clean_commit(path).is_none() {
        return Err("Switching branches requires a clean checkout with a commit.".into());
    }
    let mut args = vec!["-c", "submodule.recurse=false", "switch", "--no-guess", "--no-overwrite-ignore"];
    let commit;
    if let Some(start) = create_from {
        commit = resolve(path, start)?;
        args.extend(["--no-track", "--create", branch, &commit]);
    } else {
        resolve(path, &reference)?;
        args.extend(["--", branch]);
    }
    checked(git(path, &args, GIT_OUTPUT_LIMIT)?)?;
    Ok(())
}

pub fn pull_fast_forward(path: &Path) -> Result<()> {
    let current = status(path)?;
    let commit = current.commit.as_deref().filter(|_| current.changes.is_empty())
        .ok_or("Pull requires a clean checkout with a commit.")?;
    if current.upstream.is_none() {
        return Err("Configure a remote upstream for this branch before pulling.".into());
    }
    let branch = branch_ref(path, &current.branch)?;
    let upstream = lines(path, &[
        "for-each-ref", "--format=%(upstream:remotename)%00%(upstream)", &branch,
    ])?;
    let (remote, reference) = upstream.first().and_then(|value| value.split_once('\0'))
        .ok_or("This branch has no remote upstream.")?;
    if !reference.starts_with(&format!("refs/remotes/{remote}/")) {
        return Err("Pull requires an upstream in the remote-tracking namespace.".into());
    }
    fetch(path, remote)?;
    let incoming = resolve(path, reference)?;
    let checked_again = status(path)?;
    if checked_again.branch != current.branch || checked_again.commit.as_deref() != Some(commit)
        || !checked_again.changes.is_empty() || checked_again.upstream != current.upstream
    {
        return Err("The checkout changed during fetch. Review it before retrying.".into());
    }
    checked(git(path, &[
        "-c", "submodule.recurse=false", "merge", "--ff-only", "--no-autostash",
        "--no-overwrite-ignore", &incoming,
    ], GIT_OUTPUT_LIMIT)?)?;
    Ok(())
}

#[derive(Debug, PartialEq, Eq, serde::Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PushReview {
    pub remote: String,
    pub destination: String,
    pub branch: String,
    pub commit: String,
}

pub fn push_review(path: &Path, remote: &str, branch: &str) -> Result<PushReview> {
    configured_remote(path, remote)?;
    let reference = branch_ref(path, branch)?;
    let destinations = lines(path, &["remote", "get-url", "--push", "--all", "--", remote])?;
    let [destination] = destinations.as_slice() else {
        return Err("Push requires exactly one destination URL on the selected remote.".into());
    };
    // Keep credentials embedded in remote URLs inside Git's configuration.
    if destination.contains("://") && destination.split("://").nth(1)
        .is_some_and(|url| url.split('/').next().is_some_and(|host| host.contains('@')) && !destination.starts_with("ssh://"))
    {
        return Err("Use Git's credential helper for this remote before pushing from VibeOps.".into());
    }
    Ok(PushReview {
        remote: remote.into(),
        destination: destination.clone(),
        branch: reference.strip_prefix("refs/heads/").unwrap().into(),
        commit: resolve(path, "HEAD")?,
    })
}

pub fn push(path: &Path, reviewed: &PushReview) -> Result<()> {
    if push_review(path, &reviewed.remote, &reviewed.branch)? != *reviewed {
        return Err("The commit or destination changed. Review the push again.".into());
    }
    let reference = branch_ref(path, &reviewed.branch)?;
    let refspec = format!("{}:{reference}", reviewed.commit);
    let mirror = format!("remote.{}.mirror=false", reviewed.remote);
    let output = git_with_timeout(path, &[
        "-c", "protocol.allow=never", "-c", "protocol.https.allow=always",
        "-c", "protocol.ssh.allow=always", "-c", "protocol.file.allow=always",
        "-c", &mirror, "-c", "push.pushOption=", "-c", "push.gpgSign=false",
        "push", "--porcelain", "--no-follow-tags", "--recurse-submodules=no", "--",
        &reviewed.remote, &refspec,
    ], GIT_OUTPUT_LIMIT, Duration::from_secs(120))?;
    if !output.status.success() {
        return Err("Push was rejected or failed. Check Git authentication and whether the destination branch can fast-forward.".into());
    }
    Ok(())
}

pub fn fetch(path: &Path, remote: &str) -> Result<()> {
    configured_remote(path, remote)?;
    let refspec = format!("+refs/heads/*:refs/remotes/{remote}/*");
    let output = git_with_timeout(
        path,
        &[
            "-c",
            "protocol.allow=never",
            "-c",
            "protocol.https.allow=always",
            "-c",
            "protocol.ssh.allow=always",
            "-c",
            "protocol.file.allow=always",
            "fetch",
            "--atomic",
            "--no-tags",
            "--no-prune",
            "--no-recurse-submodules",
            "--no-auto-maintenance",
            "--no-write-fetch-head",
            "--refmap=",
            "--",
            remote,
            &refspec,
        ],
        GIT_OUTPUT_LIMIT,
        Duration::from_secs(120),
    )?;
    if !output.status.success() {
        return Err(
            "Fetch failed. Check the remote URL, network and Git authentication, then retry."
                .into(),
        );
    }
    Ok(())
}

pub fn merge_preview(path: &Path, base: &str, incoming: &str) -> Result<MergePreview> {
    let base = resolve(path, base)?;
    let incoming = resolve(path, incoming)?;
    let output = git(
        path,
        &[
            "merge-tree",
            "--write-tree",
            "--name-only",
            &base,
            &incoming,
        ],
        DIFF_LIMIT,
    )?;
    if !matches!(output.status.code(), Some(0 | 1)) || output.stdout.is_empty() {
        return Err(format!(
            "Merge preview requires Git with merge-tree --write-tree and a shared merge base. {}",
            git_error(&output)
        ));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let details = text
        .split_once('\n')
        .map_or("", |(_, details)| details)
        .trim();
    Ok(MergePreview {
        base,
        incoming,
        clean: output.status.success(),
        text: if output.truncated {
            format!("{details}\n[Output truncated]")
        } else {
            details.to_owned()
        },
    })
}

pub fn make_worktree(
    store: &Store,
    data: &Path,
    folder: &Folder,
    reference: &str,
) -> Result<Worktree> {
    let path = repo_path(folder)?;
    let commit = resolve(&path, reference)?;
    let worktree_id = id();
    let workspace_path = data.join("worktrees").join(&folder.workspace_id);
    fs::create_dir_all(&workspace_path).map_err(error)?;
    let checkout = workspace_path.join(&worktree_id);
    let item = Worktree {
        id: worktree_id,
        folder_id: folder.id.clone(),
        path: checkout
            .to_str()
            .ok_or("Application data path is not valid UTF-8.")?
            .into(),
        commit,
        created_at: now(),
    };
    checked(git_with_timeout(
        &path,
        &[
            "worktree",
            "add",
            "--detach",
            "--",
            &item.path,
            &item.commit,
        ],
        GIT_OUTPUT_LIMIT,
        Duration::from_secs(120),
    )?)?;
    if let Err(cause) = store.add_worktree(&item) {
        return Err(format!(
            "Worktree created at {} but its registration failed: {cause}",
            item.path
        ));
    }
    Ok(item)
}

pub fn remove_worktree(
    store: &Store,
    data: &Path,
    folder: &Folder,
    item: &Worktree,
) -> Result<()> {
    let repo = repo_path(folder)?;
    store.remove_worktree(&item.id, || {
        let checkout = checkout_path(data, folder, item)?;
        let current = status(&checkout)?;
        if current.branch != "(detached)"
            || current.commit.as_deref() != Some(item.commit.as_str())
        {
            return Err("The checkout changed revisions. Preserve its work before removing it with Git.".into());
        }
        let files = checked(git(
            &checkout,
            &["status", "--porcelain", "--untracked-files=normal", "--ignored"],
            GIT_OUTPUT_LIMIT,
        )?)?;
        if !files.stdout.is_empty() || files.truncated {
            return Err("The worktree contains changes, untracked files, or ignored files.".into());
        }
        checked(git_with_timeout(
            &repo,
            &["worktree", "remove", "--", &item.path],
            GIT_OUTPUT_LIMIT,
            Duration::from_secs(60),
        )?)?;
        Ok(())
    })
}
