import { invoke } from '@tauri-apps/api/core';

export type Workspace = { id: string; name: string; kind: string };
export type Project = { id: string; workspaceId: string; name: string };
export type Folder = { id: string; workspaceId: string; projectId: string; name: string; path: string; isGit: boolean };
export type Worktree = { id: string; folderId: string; path: string; commit: string; createdAt: string };
export type Status = 'todo' | 'in_progress' | 'done';
export type Entry = { id: string; title: string; markdown: string; status: Status };
export type Plan = Entry & { workspaceId: string };
export type TaskDetails = { acceptance: string; assignedProvider: string | null; assignedFolderId: string | null; dependencies: string[] };
export type Task = Entry & TaskDetails & { planId: string };
export type Profile = { id: string; folderId: string; name: string; config: string; project: string; grep: string };
type TestReport = { passed: number; failed: number; flaky: number; skipped: number; durationMs: number; verifiedCommit?: string | null };
export type Run = {
  id: string; workspaceId: string; folderId: string; taskId: string | null; worktreeId: string | null;
  kind: 'agent' | 'test'; provider: string; title: string; cwd: string;
  status: 'running' | 'succeeded' | 'failed' | 'cancelled' | 'interrupted';
  startedAt: string; finishedAt: string | null; exitCode: number | null; report: TestReport | null;
};
export type RunEvent = { sequence: number; runId: string; stream: string; kind: string; message: string; createdAt: string };
export type RunChange = { workspaceId: string; runId: string; event: RunEvent | null };
export type Pin = { folderId: string; commit: string };
export type Release = {
  id: string; workspaceId: string; name: string; createdAt: string; pins: Pin[]; requireTests: boolean;
  stagingApprovedAt: string | null; stagingEvidence: string | null; productionApprovedAt: string | null;
};
export type Provider = 'github_actions' | 'vercel' | 'supabase';
export type Environment = 'staging' | 'production';
export type StagingInput = { provider: Provider; target: string; workflow: string; workflowRef: string };
export type Dispatch = {
  id: string; provider: string; target: string; workflow: string; workflowRef: string;
  status: 'accepted' | 'rejected' | 'unknown' | 'submitting'; createdAt: string; detail: string | null;
  remoteRunId: number | null;
  remoteRun: { id: number; status: string; conclusion: string | null; updatedAt: string } | null;
};
export type CiPreview = {
  provider: Provider; environment: Environment; target: string; releaseId: string;
  manifest: string; commits: Pin[]; approved: boolean; mode: 'dry_run_only';
};
export type Snapshot = {
  workspaces: Workspace[]; projects: Project[]; folders: Folder[]; plans: Plan[]; tasks: Task[];
  worktrees: Worktree[]; profiles: Profile[]; runs: Run[]; releases: Release[];
};
export type GitStatus = {
  branch: string; commit: string | null; upstream: string | null; ahead: number; behind: number;
  changes: { path: string; code: string; originalPath: string | null }[]; branches: string[]; remotes: string[];
};
export type GitText = { text: string; truncated: boolean };
export type PushReview = { remote: string; destination: string; branch: string; commit: string };
export type MergePreview = { base: string; incoming: string; clean: boolean; text: string };
export type Capability = { id: string; name: string; executable: string | null; ready: boolean; acpAvailable: boolean; detail: string; transport: string };
export type ApprovalStep = 'staging' | 'evidence' | 'production';
export type DiffMode = 'working' | 'staged' | 'compare';
export type CursorHookConfig = {
  version: number;
  hooks: Record<string, { command: string }[]>;
};
export type WorkflowRequest = {
  endpoint: string;
  body: {
    ref: string;
    inputs: {
      vibeops_manifest: string;
      vibeops_provider: string;
      vibeops_target: string;
      vibeops_environment: string;
    };
  };
};

export const api = {
  snapshot: () => invoke<Snapshot>('snapshot'),
  workspace: (name: string, kind: string) => invoke<Workspace>('create_workspace', { name, kind }),
  renameWorkspace: (workspaceId: string, name: string, kind: string) =>
    invoke<Workspace>('rename_workspace', { workspaceId, name, kind }),
  project: (workspaceId: string, name: string) => invoke<Project>('create_project', { workspaceId, name }),
  renameProject: (workspaceId: string, projectId: string, name: string) =>
    invoke<Project>('rename_project', { workspaceId, projectId, name }),
  folder: (workspaceId: string, projectId: string, path: string, name: string) =>
    invoke<Folder>('register_folder', { workspaceId, projectId, path, name }),
  gitStatus: (workspaceId: string, folderId: string, worktreeId: string | null = null) =>
    invoke<GitStatus>('git_status', { workspaceId, folderId, worktreeId }),
  gitDiff: (workspaceId: string, folderId: string, input: { mode: DiffMode; base: string; incoming: string; worktreeId: string | null }) =>
    invoke<GitText>('git_diff', { workspaceId, folderId, ...input }),
  fetch: (workspaceId: string, folderId: string, remote: string) => invoke<void>('git_fetch', { workspaceId, folderId, remote }),
  merge: (workspaceId: string, folderId: string, base: string, incoming: string, worktreeId: string | null) =>
    invoke<MergePreview>('git_merge_preview', { workspaceId, folderId, base, incoming, worktreeId }),
  worktree: (workspaceId: string, folderId: string, reference: string) =>
    invoke<Worktree>('create_worktree', { workspaceId, folderId, reference }),
  removeWorktree: (workspaceId: string, folderId: string, worktreeId: string) =>
    invoke<void>('remove_worktree', { workspaceId, folderId, worktreeId, confirmed: true }),
  history: (workspaceId: string, folderId: string, worktreeId: string | null, reference: string) =>
    invoke<GitText>('git_history', { workspaceId, folderId, worktreeId, reference }),
  switchBranch: (workspaceId: string, folderId: string, branch: string, createFrom: string | null) =>
    invoke<void>('git_switch_branch', { workspaceId, folderId, branch, createFrom }),
  pull: (workspaceId: string, folderId: string) => invoke<void>('git_pull', { workspaceId, folderId }),
  reviewPush: (workspaceId: string, folderId: string, remote: string, branch: string) =>
    invoke<PushReview>('git_review_push', { workspaceId, folderId, remote, branch }),
  push: (workspaceId: string, folderId: string, review: PushReview) =>
    invoke<void>('git_push', { workspaceId, folderId, review, confirmed: true }),
  plan: (workspaceId: string, entry: Omit<Entry, 'id'> & { id: string | null }) =>
    invoke<string>('save_plan', { workspaceId, entry }),
  task: (workspaceId: string, planId: string, entry: Omit<Entry, 'id'> & TaskDetails & { id: string | null }) =>
    invoke<string>('save_task', { workspaceId, planId, entry }),
  capabilities: () => invoke<Capability[]>('agent_capabilities'),
  cursorHook: (workspaceId: string, folderId: string) => invoke<CursorHookConfig>('cursor_hook_setup', { workspaceId, folderId }),
  agent: (workspaceId: string, input: { folderId: string; provider: string; transport: string; title: string; prompt: string; reference: string; taskId: string | null }) =>
    invoke<Run>('start_agent', { workspaceId, input }),
  profile: (workspaceId: string, input: Omit<Profile, 'id'> & { id: string | null }) =>
    invoke<string>('save_profile', { workspaceId, input }),
  test: (workspaceId: string, profileId: string, worktreeId: string | null) =>
    invoke<Run>('start_test', { workspaceId, profileId, worktreeId }),
  events: (workspaceId: string, runId: string) => invoke<RunEvent[]>('run_events', { workspaceId, runId }),
  cancel: (workspaceId: string, runId: string) => invoke<void>('cancel_run', { workspaceId, runId }),
  release: (workspaceId: string, name: string, pins: Pin[], requireTests: boolean) =>
    invoke<Release>('create_release', { workspaceId, name, pins, requireTests }),
  readiness: (workspaceId: string, releaseId: string) => invoke<Pin[]>('release_readiness', { workspaceId, releaseId }),
  approve: (workspaceId: string, releaseId: string, step: ApprovalStep, evidence = '') =>
    invoke<void>('approve_release', { workspaceId, releaseId, step, evidence, confirmed: true }),
  preview: (workspaceId: string, releaseId: string, provider: Provider, environment: Environment, target: string) =>
    invoke<CiPreview>('ci_preview', { workspaceId, releaseId, provider, environment, target }),
  workflowPreview: (workspaceId: string, releaseId: string, input: StagingInput) =>
    invoke<WorkflowRequest>('ci_workflow_preview', { workspaceId, releaseId, input }),
  dispatches: (workspaceId: string, releaseId: string) => invoke<Dispatch[]>('ci_dispatches', { workspaceId, releaseId }),
  refreshStaging: (workspaceId: string, releaseId: string, dispatchId: string) =>
    invoke<Dispatch>('refresh_staging_run', { workspaceId, releaseId, dispatchId }),
  dispatch: (workspaceId: string, releaseId: string, input: StagingInput) =>
    invoke<Dispatch>('dispatch_staging', { workspaceId, releaseId, input, confirmed: true }),
  secret: (workspaceId: string, provider: Provider, environment: Environment, secret: string | null) =>
    invoke<void>('update_secret', { workspaceId, provider, environment, secret }),
};
