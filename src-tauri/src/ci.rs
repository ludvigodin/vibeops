use crate::{
    git,
    model::{id, now, required, Dispatch, Result, WorkflowRun},
    release::{check_tests, staging_credential, Environment, Provider},
    store::Store,
};
use serde::{Deserialize, Serialize};
use std::{io::Read, time::Duration};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StagingInput {
    pub provider: Provider,
    pub target: String,
    pub workflow: String,
    pub workflow_ref: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRequest {
    pub endpoint: String,
    pub body: DispatchBody,
}

#[derive(Serialize)]
pub struct DispatchBody {
    #[serde(rename = "ref")]
    pub workflow_ref: String,
    pub inputs: Inputs,
}

#[derive(Serialize)]
pub struct Inputs {
    pub vibeops_manifest: String,
    pub vibeops_provider: String,
    pub vibeops_target: String,
    pub vibeops_environment: &'static str,
}

pub fn prepare(
    store: &Store,
    workspace_id: &str,
    release_id: &str,
    input: &StagingInput,
) -> Result<WorkflowRequest> {
    let item = store.release(workspace_id, release_id)?;
    input
        .provider
        .preview(item.clone(), Environment::Staging, &input.target)?;
    let (owner, repo, workflow) = workflow_parts(&input.workflow)?;
    let workflow_ref = required(&input.workflow_ref, "Workflow branch or tag", 250)?;
    if workflow_ref.starts_with('-')
        || workflow_ref.contains("..")
        || workflow_ref
            .chars()
            .any(|ch| !ch.is_ascii_alphanumeric() && !"/_.-".contains(ch))
    {
        return Err("Enter a GitHub workflow branch or tag using letters, numbers, slashes, dots, dashes, or underscores.".into());
    }
    let mut commits = Vec::new();
    for pin in &item.pins {
        let folder = store.folder(workspace_id, &pin.folder_id)?;
        commits.push(serde_json::json!({"folderId": pin.folder_id, "folderName": folder.name, "commit": pin.commit}));
    }
    let manifest =
        serde_json::json!({"id": item.id, "name": item.name, "commits": commits}).to_string();
    if manifest.len() > 60_000 {
        return Err("The manifest is too large for a GitHub workflow input.".into());
    }
    Ok(WorkflowRequest {
        endpoint: format!(
            "https://api.github.com/repos/{owner}/{repo}/actions/workflows/{workflow}/dispatches"
        ),
        body: DispatchBody {
            workflow_ref,
            inputs: Inputs {
                vibeops_manifest: manifest,
                vibeops_provider: input.provider.key().into(),
                vibeops_target: input.target.trim().into(),
                vibeops_environment: "staging",
            },
        },
    })
}

fn workflow_parts(workflow: &str) -> Result<(&str, &str, &str)> {
    let mut parts = workflow.trim().split('/');
    if let (Some(owner), Some(repo), Some(workflow), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    {
        if [owner, repo, workflow].into_iter().all(identifier) {
            return Ok((owner, repo, workflow));
        }
    }
    Err("Enter the GitHub workflow as owner/repository/workflow.yml or owner/repository/workflow-ID.".into())
}

fn identifier(value: &str) -> bool {
    !value.is_empty()
        && !matches!(value, "." | "..")
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
}

pub fn dispatch(
    store: &Store,
    workspace_id: &str,
    release_id: &str,
    input: StagingInput,
) -> Result<Dispatch> {
    let release = store.release(workspace_id, release_id)?;
    if release.staging_approved_at.is_none() {
        return Err("Approve staging for this manifest before sending a workflow request.".into());
    }
    check_tests(store, &release)?;
    for pin in &release.pins {
        let folder = store.folder(workspace_id, &pin.folder_id)?;
        git::resolve(&git::repo_path(&folder)?, &pin.commit)?;
    }
    let request = prepare(store, workspace_id, release_id, &input)?;
    let client = Github::new()?;
    let token = staging_credential(workspace_id)?;
    let token = github_token(token.as_slice())?;
    let pending = Dispatch {
        id: id(),
        provider: input.provider.key().into(),
        target: input.target.trim().into(),
        workflow: input.workflow.trim().into(),
        workflow_ref: request.body.workflow_ref.clone(),
        status: "submitting".into(),
        created_at: now(),
        detail: None,
        remote_run_id: None,
        remote_run: None,
        promote: false,
        staging: None,
        production: None,
    };
    submit(store, release_id, pending, || client.send(&request, token))
}

fn github_token(bytes: &[u8]) -> Result<&str> {
    let token = std::str::from_utf8(bytes)
        .map_err(|_| "The GitHub credential is not valid UTF-8.")?
        .trim();
    if token.is_empty()
        || token
            .bytes()
            .any(|byte| !byte.is_ascii_alphanumeric() && byte != b'_')
    {
        return Err("Save a GitHub token in the GitHub Actions staging credential slot.".into());
    }
    Ok(token)
}

pub fn refresh_workflow_run(
    store: &Store,
    workspace_id: &str,
    release_id: &str,
    dispatch_id: &str,
) -> Result<Dispatch> {
    refresh_run_with(store, workspace_id, release_id, dispatch_id, |endpoint| {
        let client = Github::new()?;
        let token = staging_credential(workspace_id)?;
        client.fetch_run(endpoint, github_token(token.as_slice())?)
    })
}

pub(crate) fn refresh_run_with(
    store: &Store,
    workspace_id: &str,
    release_id: &str,
    dispatch_id: &str,
    fetch: impl FnOnce(&str) -> Result<WorkflowRun>,
) -> Result<Dispatch> {
    let item = store.dispatch(workspace_id, release_id, dispatch_id)?;
    let run_id = item.remote_run_id.filter(|id| *id > 0).filter(|_| item.status == "accepted")
        .ok_or("GitHub did not return a workflow run ID for this request. Check GitHub Actions directly.")?;
    let (owner, repo, _) = workflow_parts(&item.workflow)?;
    let mut run = fetch(&format!(
        "https://api.github.com/repos/{owner}/{repo}/actions/runs/{run_id}"
    ))?;
    if run.id != run_id
        || !identifier(&run.status)
        || run
            .conclusion
            .as_ref()
            .is_some_and(|value| !identifier(value))
    {
        return Err("GitHub returned an unexpected workflow run response.".into());
    }
    run.updated_at = chrono::DateTime::parse_from_rfc3339(&run.updated_at)
        .map_err(|_| "GitHub returned an invalid workflow timestamp.")?
        .with_timezone(&chrono::Utc)
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    store.save_workflow_run(dispatch_id, &run)?;
    store.dispatch(workspace_id, release_id, dispatch_id)
}

pub(crate) enum Outcome {
    Accepted(Option<i64>),
    Rejected(u16),
    Unknown,
}

pub(crate) fn submit(
    store: &Store,
    release_id: &str,
    mut pending: Dispatch,
    send: impl FnOnce() -> Outcome,
) -> Result<Dispatch> {
    store.reserve_dispatch(release_id, &pending)?;
    let outcome = send();
    let run_id = match &outcome {
        Outcome::Accepted(run) => run.filter(|id| *id > 0),
        _ => None,
    };
    let (status, detail) = match outcome {
        Outcome::Accepted(Some(run)) => ("accepted", format!("GitHub accepted the request. Workflow run {run}.")),
        Outcome::Accepted(None) => ("accepted", "GitHub accepted the request. Check GitHub Actions for the run result.".into()),
        Outcome::Rejected(code) => ("rejected", format!("GitHub rejected the request (HTTP {code}). Check token access, the workflow ref, and its inputs.")),
        Outcome::Unknown => ("unknown", "GitHub acceptance could not be confirmed. Check GitHub Actions before sending another request.".into()),
    };
    store.complete_dispatch(&pending.id, status, &detail, run_id)?;
    pending.remote_run_id = run_id;
    pending.status = status.into();
    pending.detail = Some(detail);
    Ok(pending)
}

struct Github(reqwest::blocking::Client);

impl Github {
    fn new() -> Result<Self> {
        reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .no_proxy()
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(20))
            .user_agent(concat!("VibeOps/", env!("CARGO_PKG_VERSION")))
            .build()
            .map(Self)
            .map_err(|_| "Could not initialize the GitHub HTTPS client.".into())
    }

    fn send(&self, request: &WorkflowRequest, token: &str) -> Outcome {
        let result = self
            .request(reqwest::Method::POST, &request.endpoint, token)
            .json(&request.body)
            .send();
        let Ok(response) = result else {
            return Outcome::Unknown;
        };
        let status = response.status();
        if status.is_success() {
            let run = if status.as_u16() == 200 {
                serde_json::from_reader::<_, serde_json::Value>(response.take(16 * 1024))
                    .ok()
                    .and_then(|body| body["workflow_run_id"].as_i64().filter(|id| *id > 0))
            } else {
                None
            };
            Outcome::Accepted(run)
        } else if status.is_client_error() {
            Outcome::Rejected(status.as_u16())
        } else {
            Outcome::Unknown
        }
    }
    fn request(
        &self,
        method: reqwest::Method,
        endpoint: &str,
        token: &str,
    ) -> reqwest::blocking::RequestBuilder {
        self.0
            .request(method, endpoint)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2026-03-10")
            .bearer_auth(token)
    }

    fn fetch_run(&self, endpoint: &str, token: &str) -> Result<WorkflowRun> {
        let response = self
            .request(reqwest::Method::GET, endpoint, token)
            .send()
            .map_err(|_| "Could not reach GitHub to check workflow status.")?;
        if !response.status().is_success() {
            return Err(format!(
                "GitHub could not return this workflow run (HTTP {}).",
                response.status().as_u16()
            ));
        }
        serde_json::from_reader(response.take(1024 * 1024))
            .map_err(|_| "Could not read the GitHub workflow run response.".into())
    }
}
