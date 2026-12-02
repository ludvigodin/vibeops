import { listen } from '@tauri-apps/api/event';
import { Activity as ActivityIcon, ArrowLeft, Bot, ChevronRight, CircleStop, FlaskConical, Play, Plus, RefreshCw, Terminal } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { api, type Capability, type Folder, type Plan, type Profile, type Run, type RunChange, type RunEvent, type Task, type Workspace, type Worktree } from '../api';
import { Badge, Empty, ErrorBox, Field, Header, Modal, date, short, useAction } from '../ui';

export function GlobalAgents({ workspaces, runs, openRun }: { workspaces: Workspace[]; runs: Run[]; openRun: (run: Run) => void }) {
  const [workspaceId, setWorkspace] = useState('');
  const [activeOnly, setActiveOnly] = useState(false);
  const sessions = runs.filter(run => run.kind === 'agent'
    && (!workspaceId || run.workspaceId === workspaceId) && (!activeOnly || run.status === 'running'));
  return <>
    <Header title="All agents" description="Follow sessions across your workspaces." />
    <section className="panel">
      <div className="panel-body inline-form">
        <Field label="Filter by workspace"><select value={workspaceId} onChange={event => setWorkspace(event.target.value)}>
          <option value="">All workspaces</option>
          {workspaces.map(workspace => <option key={workspace.id} value={workspace.id}>{workspace.name}</option>)}
        </select></Field>
        <label className="check"><input type="checkbox" checked={activeOnly} onChange={event => setActiveOnly(event.target.checked)} />Running only</label>
      </div>
      {!sessions.length && <Empty icon={Bot} title="No matching sessions" />}
      {sessions.map(run => <button key={run.id} type="button" className="list-row row-button" onClick={() => openRun(run)}>
        <span className="row-label"><strong>{run.title}</strong><small>{workspaces.find(workspace => workspace.id === run.workspaceId)?.name} · {run.provider} · {date(run.startedAt)}</small></span>
        <RunBadge run={run} /><ChevronRight size={16} />
      </button>)}
    </section>
  </>;
}

export function Agents({ workspaceId, folders, plans, tasks, runs, initialTask, refresh, openRun }: {
  workspaceId: string; folders: Folder[]; plans: Plan[]; tasks: Task[]; runs: Run[];
  initialTask?: Task;
  refresh: () => Promise<void>; openRun: (run: Run) => void;
}) {
  const [capabilities, setCapabilities] = useState<Capability[]>([]);
  const [dialog, setDialog] = useState(Boolean(initialTask));
  const [loadError, setLoadError] = useState('');
  const action = useAction();
  useEffect(() => {
    let current = true;
    api.capabilities().then(items => { if (current) setCapabilities(items); }, error => { if (current) setLoadError(String(error)); });
    return () => { current = false; };
  }, []);
  const ready = capabilities.filter(provider => provider.ready || provider.acpAvailable);
  return <>
    <Header title="Agents" description="Start local CLI sessions and follow their activity."
      actions={<button type="button" className="button primary" disabled={!ready.length || !folders.length} onClick={() => setDialog(true)}><Plus size={17} />New session</button>} />
    <ErrorBox message={action.error || loadError} />
    <section className="panel">
      <div className="panel-heading"><h2><Bot size={18} />Installed providers</h2>
        <button type="button" className="button secondary small-button" disabled={action.busy} onClick={() => void action.run(async () => {
          setCapabilities(await api.capabilities()); setLoadError('');
        })}><RefreshCw size={14} />Scan CLIs</button>
      </div>
      {!capabilities.length && !loadError && <p className="row-note">Checking local provider capabilities…</p>}
      {capabilities.map(provider => <div className="list-row" key={provider.id}>
        <span className="tile small violet"><Bot size={16} /></span>
        <span className="row-label"><strong>{provider.name}</strong><small>{provider.detail}</small>
          {provider.executable && <small className="mono">{provider.executable}</small>}</span>
        <Badge status={provider.ready || provider.acpAvailable ? 'ready' : 'todo'} label={provider.ready ? provider.acpAvailable ? 'CLI and ACP available' : 'CLI ready' : provider.acpAvailable ? 'ACP available' : 'Unavailable'} />
      </div>)}
    </section>
    <CursorHooks workspaceId={workspaceId} folders={folders} />
    <RunHistory runs={runs} openRun={openRun} kind="agent" />
    {dialog && (ready.length > 0 && folders.length > 0
      ? <AgentForm workspaceId={workspaceId} folders={folders} plans={plans} tasks={tasks} providers={ready} initialTask={initialTask}
        close={() => setDialog(false)} saved={async run => { await refresh(); setDialog(false); openRun(run); }} />
      : <p className="row-note">A registered folder and an available provider are required to launch this task.</p>)}
  </>;
}

function CursorHooks({ workspaceId, folders }: { workspaceId: string; folders: Folder[] }) {
  const [folderId, setFolder] = useState(folders[0]?.id ?? '');
  const [config, setConfig] = useState<unknown>();
  const action = useAction();
  return <section className="panel spaced">
    <div className="panel-heading"><h2><ActivityIcon />Cursor IDE hooks</h2><span className="tag">Observe only</span></div>
    <div className="panel-body stack">
      <p className="muted-text">Connect an open Cursor project to receive session and tool activity. Add the generated entries to that project’s <code>.cursor/hooks.json</code>, replacing any earlier VibeOps entries.</p>
      <div className="inline-form">
        <Field label="Observed folder"><select value={folderId} onChange={event => { setFolder(event.target.value); setConfig(undefined); }}>
          {!folders.length && <option value="">Register a folder first</option>}
          {folders.map(folder => <option key={folder.id} value={folder.id}>{folder.name} · {folder.path}</option>)}
        </select></Field>
        <button type="button" className="button secondary" disabled={action.busy || !folderId} onClick={() => void action.run(async () => {
          setConfig(await api.cursorHook(workspaceId, folderId));
        })}>Generate hook configuration</button>
      </div>
      <ErrorBox message={action.error} />
      {config !== undefined && <pre className="code-output preview selectable">{JSON.stringify(config, null, 2)}</pre>}
    </div>
  </section>;
}

function AgentForm({ workspaceId, folders, plans, tasks, providers, initialTask, close, saved }: {
  workspaceId: string; folders: Folder[]; plans: Plan[]; tasks: Task[]; providers: Capability[];
  initialTask?: Task;
  close: () => void; saved: (run: Run) => Promise<void>;
}) {
  const initialProvider = providers.find(item => item.id === initialTask?.assignedProvider) ?? providers[0];
  const [folderId, setFolder] = useState(initialTask?.assignedFolderId ?? folders[0]?.id ?? '');
  const [provider, setProvider] = useState(initialProvider?.id ?? '');
  const [transport, setTransport] = useState(initialProvider?.acpAvailable ? 'acp' : 'cli');
  const selectedProvider = providers.find(item => item.id === provider);
  const [title, setTitle] = useState(initialTask?.title ?? '');
  const [prompt, setPrompt] = useState('');
  const [taskId, setTask] = useState(initialTask?.id ?? '');
  const [reference, setRef] = useState('HEAD');
  const action = useAction();
  const git = folders.find(folder => folder.id === folderId)?.isGit;
  const task = tasks.find(item => item.id === taskId);
  const assignmentMismatch = (task?.assignedProvider && task.assignedProvider !== provider)
    || (task?.assignedFolderId && task.assignedFolderId !== folderId);
  return <Modal title="New agent session" submit="Start session" onClose={close} busy={action.busy} error={action.error}
    disabled={Boolean(assignmentMismatch)}
    onSubmit={() => void action.run(async () => saved(await api.agent(workspaceId,
      { folderId, provider, transport, title, prompt, reference, taskId: taskId || null })))}>
    <Field label="Session name"><input required value={title} onChange={event => setTitle(event.target.value)} maxLength={150} /></Field>
    <div className="form-grid">
      <Field label="Provider"><select value={provider} onChange={event => {
        setProvider(event.target.value);
        setTransport(providers.find(item => item.id === event.target.value)?.acpAvailable ? 'acp' : 'cli');
      }}>
        {providers.map(item => <option key={item.id} value={item.id}>{item.name}</option>)}
      </select></Field>
      <Field label="Folder"><select value={folderId} onChange={event => setFolder(event.target.value)}>
        {folders.map(folder => <option key={folder.id} value={folder.id}>{folder.name} · {folder.path}</option>)}
      </select></Field>
    </div>
    <Field label="Transport" hint="ACP checks its protocol version and read-only capability before sending the prompt.">
      <select value={transport} onChange={event => setTransport(event.target.value)}>
        {selectedProvider?.acpAvailable && <option value="acp">Agent Client Protocol</option>}
        {selectedProvider?.ready && <option value="cli">Provider CLI</option>}
      </select>
    </Field>
    {git && <Field label="Worktree revision" hint="VibeOps creates a separate detached checkout for this session."><input required value={reference} onChange={event => setRef(event.target.value)} /></Field>}
    <Field label="Linked task (optional)" hint="The selected task description is appended to the prompt.">
      <select value={taskId} onChange={event => {
        const linked = tasks.find(item => item.id === event.target.value);
        const assigned = providers.find(item => item.id === linked?.assignedProvider);
        if (assigned) { setProvider(assigned.id); setTransport(assigned.acpAvailable ? 'acp' : 'cli'); }
        if (linked?.assignedFolderId) setFolder(linked.assignedFolderId);
        setTask(event.target.value);
      }}><option value="">No task</option>
        {tasks.map(task => <option key={task.id} value={task.id}>{plans.find(plan => plan.id === task.planId)?.title} · {task.title}</option>)}</select>
    </Field>
    {assignmentMismatch && <p className="row-note">Select the assigned provider and folder. If the assigned provider is unavailable, update the task assignment.</p>}
    <Field label="Prompt" hint={provider === 'claude' && transport === 'cli' ? 'Claude CLI can read, list, and search files.' : 'Sessions use the provider’s read-only mode.'}><textarea required rows={5} value={prompt} onChange={event => setPrompt(event.target.value)} maxLength={32000} /></Field>
  </Modal>;
}

export function Tests({ workspaceId, folders, profiles, worktrees, runs, refresh, openRun }: {
  workspaceId: string; folders: Folder[]; profiles: Profile[]; worktrees: Worktree[]; runs: Run[];
  refresh: () => Promise<void>; openRun: (run: Run) => void;
}) {
  const [editing, setEditing] = useState<Profile | 'new'>();
  const [launching, setLaunching] = useState<Profile>();
  return <>
    <Header title="Testing" description="Run local Playwright suites and review their results."
      actions={<button type="button" className="button primary" disabled={!folders.length} onClick={() => setEditing('new')}><Plus size={17} />New profile</button>} />
    <section className="panel">
      <div className="panel-heading"><h2><FlaskConical size={18} />Playwright profiles</h2></div>
      {!profiles.length && <Empty icon={FlaskConical} title="No test profiles yet"
        description={folders.length ? 'Add a profile for a folder with Playwright installed.' : 'Register a project folder before adding a test profile.'} />}
      {profiles.map(profile => <div className="list-row" key={profile.id}>
        <span className="tile small blue"><FlaskConical size={16} /></span>
        <span className="row-label"><strong>{profile.name}</strong><small>{folders.find(folder => folder.id === profile.folderId)?.name}
          {profile.config && ` · ${profile.config}`}{profile.project && ` · ${profile.project}`}</small></span>
        <button type="button" className="button secondary small-button" onClick={() => setEditing(profile)}>Edit</button>
        <button type="button" className="button primary small-button" onClick={() => setLaunching(profile)}><Play size={14} />Run</button>
      </div>)}
    </section>
    <RunHistory runs={runs} openRun={openRun} kind="test" />
    {editing && <ProfileForm workspaceId={workspaceId} folders={folders} profile={editing === 'new' ? undefined : editing}
      close={() => setEditing(undefined)} saved={async () => { await refresh(); setEditing(undefined); }} />}
    {launching && <TestForm workspaceId={workspaceId} profile={launching} folders={folders}
      worktrees={worktrees.filter(tree => tree.folderId === launching.folderId)} close={() => setLaunching(undefined)}
      saved={async run => { await refresh(); setLaunching(undefined); openRun(run); }} />}
  </>;
}

function ProfileForm({ workspaceId, folders, profile, close, saved }: {
  workspaceId: string; folders: Folder[]; profile?: Profile; close: () => void; saved: () => Promise<void>;
}) {
  const [folderId, setFolder] = useState(profile?.folderId ?? folders[0]?.id ?? '');
  const [name, setName] = useState(profile?.name ?? '');
  const [config, setConfig] = useState(profile?.config ?? '');
  const [project, setProject] = useState(profile?.project ?? '');
  const [grep, setGrep] = useState(profile?.grep ?? '');
  const action = useAction();
  return <Modal title={profile ? 'Edit Playwright profile' : 'New Playwright profile'} submit="Save profile" onClose={close} busy={action.busy} error={action.error}
    onSubmit={() => void action.run(async () => { await api.profile(workspaceId, { id: profile?.id ?? null, folderId, name, config, project, grep }); await saved(); })}>
    <Field label="Profile name"><input required value={name} onChange={event => setName(event.target.value)} maxLength={100} /></Field>
    <Field label="Folder"><select value={folderId} disabled={!!profile} onChange={event => setFolder(event.target.value)}>
      {folders.map(folder => <option key={folder.id} value={folder.id}>{folder.name} · {folder.path}</option>)}
    </select></Field>
    <Field label="Config file (optional)" hint="Relative to the selected run folder. Leave blank for Playwright’s default lookup.">
      <input value={config} onChange={event => setConfig(event.target.value)} placeholder="playwright.config.ts" />
    </Field>
    <Field label="Playwright project (optional)"><input value={project} onChange={event => setProject(event.target.value)} placeholder="chromium" /></Field>
    <Field label="Test title filter (optional)"><input value={grep} onChange={event => setGrep(event.target.value)} placeholder="Regex passed to --grep" /></Field>
  </Modal>;
}

function TestForm({ workspaceId, profile, folders, worktrees, close, saved }: {
  workspaceId: string; profile: Profile; folders: Folder[]; worktrees: Worktree[];
  close: () => void; saved: (run: Run) => Promise<void>;
}) {
  const [worktreeId, setWorktree] = useState('');
  const action = useAction();
  return <Modal title={`Run ${profile.name}`} submit="Start tests" onClose={close} busy={action.busy} error={action.error}
    onSubmit={() => void action.run(async () => saved(await api.test(workspaceId, profile.id, worktreeId || null)))}>
    <Field label="Run from" hint="Playwright executes the selected folder’s configuration and tests with your local OS permissions.">
      <select value={worktreeId} onChange={event => setWorktree(event.target.value)}>
        <option value="">Registered folder · {folders.find(folder => folder.id === profile.folderId)?.path}</option>
        {worktrees.map(tree => <option key={tree.id} value={tree.id}>Worktree · {short(tree.commit)} · {tree.id.slice(0, 6)}</option>)}
      </select>
    </Field>
  </Modal>;
}

function RunHistory({ runs, openRun, kind }: { runs: Run[]; openRun: (run: Run) => void; kind: 'agent' | 'test' }) {
  return <section className="panel spaced">
    <div className="panel-heading"><h2><Terminal size={17} />{kind === 'agent' ? 'Session history' : 'Run history'}</h2></div>
    {!runs.length ? <Empty icon={Terminal} title={kind === 'agent' ? 'No sessions yet' : 'No test runs yet'} />
      : runs.map(run => <button type="button" key={run.id} className="list-row row-button" onClick={() => openRun(run)}>
        <span className="row-label"><strong>{run.title}</strong><small>{date(run.startedAt)} · {run.provider}
          {run.report && ` · ${run.report.passed} passed · ${run.report.failed} failed`}</small></span>
        <RunBadge run={run} /><ChevronRight size={16} />
      </button>)}
  </section>;
}

function RunBadge({ run }: { run: Run }) {
  return <Badge status={run.status} label={run.kind === 'agent' && run.status === 'succeeded' ? 'Completed' : undefined} />;
}

function mergeEvents(existing: RunEvent[], incoming: RunEvent[]) {
  const events = new Map(existing.map(event => [event.sequence, event]));
  for (const event of incoming) events.set(event.sequence, event);
  return [...events.values()].sort((first, second) => first.sequence - second.sequence).slice(-500);
}

export function RunDetail({ run, back, inspectWorktree }: { run: Run; back: () => void; inspectWorktree?: () => void }) {
  const [events, setEvents] = useState<RunEvent[]>([]);
  const [loadError, setLoadError] = useState('');
  const output = useRef<HTMLDivElement>(null);
  const pin = useRef(true);
  const action = useAction();
  const { workspaceId, id } = run;
  useEffect(() => {
    let current = true;
    let stop: (() => void) | undefined;
    async function subscribe() {
      try {
        stop = await listen<RunChange>('run-change', ({ payload }) => {
          if (!current || payload.runId !== id || !payload.event) return;
          const event = payload.event;
          setEvents(previous => mergeEvents(previous, [event]));
        });
        if (!current) { stop(); return; }
      } catch (cause) {
        if (current) setLoadError(`Live updates unavailable. ${String(cause)}`);
      }
      try {
        const saved = await api.events(workspaceId, id);
        if (current) setEvents(previous => mergeEvents(previous, saved));
      } catch (cause) { if (current) setLoadError(String(cause)); }
    }
    void subscribe();
    return () => { current = false; stop?.(); };
  }, [workspaceId, id]);
  useEffect(() => {
    if (events.length && pin.current && output.current) output.current.scrollTop = output.current.scrollHeight;
  }, [events]);

  return <>
    <button type="button" className="text-button back" onClick={back}><ArrowLeft size={16} />{run.kind === 'agent' ? 'Agents' : 'Testing'}</button>
    <Header title={run.title} description={<code className="header-path">{run.cwd}</code>} actions={<>
      <RunBadge run={run} />
      {inspectWorktree && <button type="button" className="button secondary" onClick={inspectWorktree}>Inspect worktree</button>}
      {run.status === 'running' && run.provider !== 'cursor_ide' && <button type="button" className="button danger" disabled={action.busy}
        onClick={() => void action.run(() => api.cancel(workspaceId, id))}><CircleStop size={16} />Stop run</button>}
    </>} />
    <ErrorBox message={action.error || loadError} />
    <section className="panel">
      <div className="panel-heading"><h2><Terminal size={17} />Run details</h2><span className="tag">{run.provider === 'cursor_ide' ? 'Cursor IDE · hooks' : run.provider}</span></div>
      <div className="panel-body git-summary">
        <div><small>Started</small><strong>{date(run.startedAt)}</strong></div>
        <div><small>Finished</small><strong>{run.finishedAt ? date(run.finishedAt) : 'In progress'}</strong></div>
        <div><small>Exit code</small><code>{run.exitCode ?? '—'}</code></div>
      </div>
    </section>
    {run.report && <section className="panel spaced">
      <div className="panel-heading"><h2><FlaskConical size={17} />Playwright results</h2><span className="tag">{run.report.verifiedCommit ? `Verified ${short(run.report.verifiedCommit)} · ` : ''}{(run.report.durationMs / 1000).toFixed(2)} s</span></div>
      <div className="panel-body git-summary results">
        <div><small>Passed</small><strong>{run.report.passed}</strong></div><div><small>Failed</small><strong>{run.report.failed}</strong></div>
        <div><small>Flaky</small><strong>{run.report.flaky}</strong></div><div><small>Skipped</small><strong>{run.report.skipped}</strong></div>
      </div>
    </section>}
    <section className="panel spaced">
      <div className="panel-heading"><h2><Terminal size={17} />Run log</h2><span className="tag">Last 500 events</span></div>
      <div className="run-output" ref={output} onScroll={event => {
        const node = event.currentTarget;
        pin.current = node.scrollHeight - node.clientHeight - node.scrollTop < 28;
      }}>
        {!events.length && <p className="muted-text">{run.status === 'running' ? 'Waiting for output…' : 'This run produced no captured output.'}</p>}
        {events.map(event => <div className={`log-line ${event.stream}`} key={event.sequence}>
          <span>{event.kind}</span><pre>{event.message}</pre>
        </div>)}
      </div>
    </section>
  </>;
}
