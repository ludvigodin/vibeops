use crate::{
    acp,
    local_process::{self, Launch, Protocol},
    model::{error, required, Result},
};
use serde::Serialize;
use std::{
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

const AGENTS: [Adapter; 3] = [Adapter::Cursor, Adapter::Codex, Adapter::Claude];

#[derive(Clone, Copy)]
pub enum Adapter {
    Cursor,
    Codex,
    Claude,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capability {
    id: &'static str,
    name: &'static str,
    executable: Option<String>,
    ready: bool,
    detail: String,
    transport: &'static str,
    acp_available: bool,
}

impl Adapter {
    pub fn from_id(id: &str) -> Result<Self> {
        AGENTS
            .into_iter()
            .find(|adapter| adapter.name().0 == id)
            .ok_or("Unknown agent provider.".into())
    }

    fn name(self) -> (&'static str, &'static str) {
        match self {
            Self::Cursor => ("cursor", "Cursor"),
            Self::Codex => ("codex", "Codex"),
            Self::Claude => ("claude", "Claude Code"),
        }
    }

    fn candidates(self) -> Vec<PathBuf> {
        let paths = local_process::search_paths();
        let names: &[&str] = match self {
            Self::Cursor => &["cursor-agent", "agent"],
            Self::Codex => &["codex"],
            Self::Claude => &["claude"],
        };
        let mut candidates: Vec<_> = names
            .iter()
            .filter_map(|name| local_process::find_on_path(name, &paths))
            .collect();
        if cfg!(target_os = "macos") && matches!(self, Self::Codex) {
            candidates.push(PathBuf::from("/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex"));
        }
        candidates
            .into_iter()
            .filter(|path| local_process::executable(path))
            .collect()
    }

    pub fn acp_command(self, probe_dir: &Path) -> Option<(PathBuf, &'static [&'static str])> {
        match self {
            Self::Cursor => self
                .candidates()
                .into_iter()
                .find(|path| {
                    help(path, probe_dir, &["acp", "--help"]).is_ok_and(|text| {
                        text.lines().any(|line| {
                            line.to_ascii_lowercase().contains("usage:") && line.contains("acp")
                        })
                    })
                })
                .map(|path| (path, &["acp"][..])),
            Self::Codex => local_process::find_program("codex-acp").map(|path| (path, &[][..])),
            Self::Claude => {
                local_process::find_program("claude-agent-acp").map(|path| (path, &[][..]))
            }
        }
    }

    pub fn build_acp(
        executable: &Path,
        args: &[&str],
        cwd: &Path,
        prompt: String,
    ) -> Result<Launch> {
        let cwd_text = cwd
            .to_str()
            .ok_or("ACP requires a UTF-8 working directory.")?;
        let mut command = local_process::local_command(executable, cwd);
        command.args(args);
        Ok(Launch {
            command,
            protocol: Protocol::Acp,
            report_dir: None,
            acp: Some(acp::Session::new(cwd_text.to_owned(), prompt)),
            test_commit: None,
            test_profile: None,
        })
    }

    fn verify(self, cwd: &Path) -> std::result::Result<PathBuf, (Option<PathBuf>, String)> {
        let candidates = self.candidates();
        if candidates.is_empty() {
            return Err((
                None,
                match self {
                    Self::Cursor => "Install the Cursor CLI (cursor-agent or agent).",
                    Self::Codex => "Install the Codex CLI.",
                    Self::Claude => "Install Claude Code.",
                }
                .into(),
            ));
        }
        let mut detail = String::new();
        for candidate in &candidates {
            let (args, required_flags): (&[&str], &[&str]) = match self {
                Self::Cursor => (
                    &["--help"],
                    &[
                        "cursor",
                        "--print",
                        "--output-format",
                        "stream-json",
                        "--mode",
                        "ask",
                        "--sandbox",
                    ],
                ),
                Self::Codex => (
                    &["exec", "--help"],
                    &[
                        "--json",
                        "--sandbox",
                        "read-only",
                        "--skip-git-repo-check",
                        "--ignore-user-config",
                    ],
                ),
                Self::Claude => (
                    &["--help"],
                    &[
                        "--print",
                        "--output-format",
                        "stream-json",
                        "--tools",
                        "--strict-mcp-config",
                        "--setting-sources",
                        "--disallowedTools",
                    ],
                ),
            };
            match help(candidate, cwd, args) {
                Ok(help) if advertises_flags(&help, required_flags) => return Ok(candidate.clone()),
                Ok(_) => detail = "The executable does not advertise the required non-interactive flags. Update or reinstall its CLI.".into(),
                Err(cause) => detail = cause,
            }
        }
        Err((candidates.into_iter().next(), detail))
    }

    fn prepare(self, executable: &Path, cwd: &Path, prompt: &str) -> Result<Launch> {
        let prompt = required(prompt, "Agent prompt", 32_000)?;
        let mut command = local_process::local_command(executable, cwd);
        let protocol = match self {
            Self::Cursor => {
                command.args([
                    "--print",
                    "--output-format",
                    "stream-json",
                    "--mode",
                    "ask",
                    "--sandbox",
                    "enabled",
                    "--",
                    &prompt,
                ]);
                Protocol::Cursor
            }
            Self::Codex => {
                command.args([
                    "exec",
                    "--json",
                    "--sandbox",
                    "read-only",
                    "--ignore-user-config",
                    "--skip-git-repo-check",
                    "-c",
                    "approval_policy=\"never\"",
                    "--",
                    &prompt,
                ]);
                Protocol::Codex
            }
            Self::Claude => {
                command.args([
                    "--print",
                    "--verbose",
                    "--output-format",
                    "stream-json",
                    "--tools",
                    "Read,Glob,Grep",
                    "--strict-mcp-config",
                    "--disallowedTools",
                    "mcp__*",
                    "--setting-sources",
                    "",
                    "--",
                    &prompt,
                ]);
                Protocol::Claude
            }
        };
        Ok(Launch {
            command,
            protocol,
            report_dir: None,
            acp: None,
            test_commit: None,
            test_profile: None,
        })
    }

    pub fn checked(self, cwd: &Path) -> Result<(Self, PathBuf)> {
        self.verify(cwd)
            .map(|path| (self, path))
            .map_err(|(_, detail)| detail)
    }

    pub fn build(self, executable: &Path, cwd: &Path, prompt: &str) -> Result<Launch> {
        self.prepare(executable, cwd, prompt)
    }
}

pub fn capabilities(cwd: &Path) -> Vec<Capability> {
    AGENTS
        .into_iter()
        .map(|adapter| {
            let (id, name) = adapter.name();
            let (path, ready, detail) = match adapter.verify(cwd) {
                Ok(path) => (
                    Some(path),
                    true,
                    "Required CLI flags found. Provider sign-in is checked when a session starts."
                        .into(),
                ),
                Err((path, detail)) => (path, false, detail),
            };
            Capability {
                id,
                name,
                executable: path.map(|path| path.to_string_lossy().into_owned()),
                ready,
                detail,
                transport: "CLI",
                acp_available: adapter.acp_command(cwd).is_some(),
            }
        })
        .collect()
}

fn advertises_flags(help: &str, required: &[&str]) -> bool {
    let help = help.to_ascii_lowercase();
    required
        .iter()
        .all(|flag| help.contains(&flag.to_ascii_lowercase()))
}

fn help(executable: &Path, cwd: &Path, args: &[&str]) -> Result<String> {
    let mut output = tempfile::tempfile().map_err(error)?;
    let mut command = local_process::local_command(executable, cwd);
    command
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::from(output.try_clone().map_err(error)?));
    local_process::own_process_group(&mut command);
    let mut child = command
        .spawn()
        .map_err(|cause| format!("CLI probe failed: {cause}"))?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(status)) => return Err(format!("CLI help returned {status}.")),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                local_process::terminate(&mut child);
                let _ = child.wait();
                return Err("CLI help did not complete successfully.".into());
            }
        }
    }
    output.seek(SeekFrom::Start(0)).map_err(error)?;
    let mut data = Vec::new();
    output
        .take(256 * 1024)
        .read_to_end(&mut data)
        .map_err(error)?;
    Ok(String::from_utf8_lossy(&data).into_owned())
}

#[cfg(test)]
mod tests {
    use super::advertises_flags;

    #[test]
    fn cli_probe_recognizes_claude_mixed_case_options() {
        let help = "--print --tools --disallowedTools --output-format stream-json";
        assert!(advertises_flags(
            help,
            &["--print", "--disallowedTools", "stream-json"]
        ));
        assert!(!advertises_flags(help, &["--strict-mcp-config"]));
    }
}
