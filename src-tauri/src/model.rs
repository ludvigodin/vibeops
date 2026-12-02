use serde::{Deserialize, Serialize};
use std::fmt::Display;

pub type Result<T> = std::result::Result<T, String>;

pub fn error(cause: impl Display) -> String {
    cause.to_string()
}

pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub fn id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

pub fn required(value: &str, label: &str, max_bytes: usize) -> Result<String> {
    let value = value.trim();
    if value.is_empty() || value.len() > max_bytes || value.contains('\0') {
        return Err(format!("{label} must contain 1–{max_bytes} bytes of text."));
    }
    Ok(value.to_owned())
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    pub id: String,
    pub name: String,
    pub kind: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub workspace_id: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    pub id: String,
    pub workspace_id: String,
    pub project_id: String,
    pub name: String,
    pub path: String,
    pub is_git: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub id: String,
    pub workspace_id: String,
    pub title: String,
    pub markdown: String,
    pub status: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub plan_id: String,
    pub title: String,
    pub markdown: String,
    pub status: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Worktree {
    pub id: String,
    pub folder_id: String,
    pub path: String,
    pub commit: String,
    pub created_at: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestProfile {
    pub id: String,
    pub folder_id: String,
    pub name: String,
    pub config: String,
    pub project: String,
    pub grep: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestSummary {
    pub passed: u64,
    pub failed: u64,
    pub flaky: u64,
    pub skipped: u64,
    pub duration_ms: u64,
    pub verified_commit: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub id: String,
    pub workspace_id: String,
    pub folder_id: String,
    pub task_id: Option<String>,
    pub worktree_id: Option<String>,
    pub kind: String,
    pub provider: String,
    pub title: String,
    pub cwd: String,
    pub status: String,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub exit_code: Option<i32>,
    pub report: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunEvent {
    pub sequence: i64,
    pub run_id: String,
    pub stream: String,
    pub kind: String,
    pub message: String,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunChange {
    pub workspace_id: String,
    pub run_id: String,
    pub event: Option<RunEvent>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pin {
    pub folder_id: String,
    pub commit: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    pub id: String,
    pub workspace_id: String,
    pub name: String,
    pub created_at: String,
    pub pins: Vec<Pin>,
    pub require_tests: bool,
    pub staging_approved_at: Option<String>,
    pub staging_evidence: Option<String>,
    pub production_approved_at: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dispatch {
    pub id: String,
    pub provider: String,
    pub target: String,
    pub workflow: String,
    pub workflow_ref: String,
    pub status: String,
    pub created_at: String,
    pub detail: Option<String>,
    pub remote_run_id: Option<i64>,
    pub remote_run: Option<WorkflowRun>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all(serialize = "camelCase"))]
pub struct WorkflowRun {
    pub id: i64,
    pub status: String,
    pub conclusion: Option<String>,
    pub updated_at: String,
}
