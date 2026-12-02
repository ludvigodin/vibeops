import { getVersion } from '@tauri-apps/api/app';
import { isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { relaunch } from '@tauri-apps/plugin-process';
import { check, type Update } from '@tauri-apps/plugin-updater';
import { Activity, Bot, ChevronRight, ChevronsUpDown, FlaskConical, FolderOpen, Layers3, LayoutDashboard, ListTodo, Pencil, Plug2, Plus, Rocket } from 'lucide-react';
import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import '@fontsource/outfit/latin-500.css';
import '@fontsource/outfit/latin-600.css';
import '@fontsource/outfit/latin-700.css';
import { api, type Run, type RunChange, type Snapshot, type Task, type Workspace } from './api';
import { Empty, ErrorBox, Field, Header, Modal, useAction } from './ui';
import { Dashboard, type Page } from './views/Dashboard';
import { Projects } from './views/Projects';
import { Plans } from './views/Plans';
import { Agents, GlobalAgents, RunDetail, Tests } from './views/Runs';
import { Integrations, Releases } from './views/Releases';
import logoMark from './assets/logo-mark.png';
import './style.css';

const pages = [
  { id: 'overview', name: 'Overview', icon: LayoutDashboard },
  { id: 'projects', name: 'Projects', icon: FolderOpen },
  { id: 'plans', name: 'Plans', icon: ListTodo },
  { id: 'agents', name: 'Agents', icon: Bot },
  { id: 'tests', name: 'Testing', icon: FlaskConical },
  { id: 'releases', name: 'Releases', icon: Rocket },
  { id: 'integrations', name: 'Integrations', icon: Plug2 },
] as const;

function useAppUpdate(enabled: boolean) {
  const [version, setVersion] = useState('0.1.0');
  const [available, setAvailable] = useState<Update | null>(null);
  const [busy, setBusy] = useState(false);
  const [label, setLabel] = useState('Downloading…');
  const [error, setError] = useState('');

  useEffect(() => {
    if (!enabled) return;
    let active = true;
    getVersion().then(value => { if (active) setVersion(value); }).catch(() => undefined);
    check().then(update => { if (active) setAvailable(update); }).catch(() => undefined);
    return () => { active = false; };
  }, [enabled]);

  async function install() {
    if (!available || busy) return;
    setBusy(true);
    setError('');
    setLabel('Downloading…');
    try {
      await available.downloadAndInstall(event => {
        if (event.event === 'Finished') setLabel('Installing…');
      });
      setLabel('Restarting…');
      await relaunch();
    } catch (cause) {
      setBusy(false);
      setError(cause instanceof Error ? cause.message : String(cause));
    }
  }

  return { version, available, busy, label, error, install };
}

function App() {
  const [data, setData] = useState<Snapshot>();
  const [workspaceId, setWorkspaceId] = useState(() => localStorage.getItem('vibeops.workspace') ?? '');
  const [page, setPage] = useState<Page>('overview');
  const [activeRun, setActiveRun] = useState<Run>();
  const [linkedTask, setLinkedTask] = useState<Task>();
  const [checkout, setCheckout] = useState<{ folderId: string; worktreeId: string }>();
  const [workspaceDialog, setWorkspaceDialog] = useState<'new' | Workspace>();
  const [error, setError] = useState('');
  const [eventError, setEventError] = useState('');
  const sequence = useRef(0);
  const desktop = isTauri();
  const appUpdate = useAppUpdate(desktop && import.meta.env.PROD);
  const workspace = data?.workspaces.find(item => item.id === workspaceId);
  const currentId = workspace?.id ?? '';
  const main = useRef<HTMLElement>(null);

  const refresh = useCallback(async () => {
    const generation = ++sequence.current;
    try {
      const result = await api.snapshot();
      if (sequence.current === generation) { setData(result); setError(''); }
    } catch (cause) {
      if (sequence.current === generation) setError(String(cause));
      throw cause;
    }
  }, []);

  useEffect(() => {
    if (!data || !workspaceId) return;
    if (data.workspaces.some(item => item.id === workspaceId)) return;
    setWorkspaceId('');
    localStorage.setItem('vibeops.workspace', '');
  }, [data, workspaceId]);

  useEffect(() => {
    if (!desktop) return;
    let active = true;
    let unlisten: (() => void) | undefined;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const update = () => { void refresh().catch(() => undefined); };
    update();
    listen<RunChange>('run-change', ({ payload }) => {
      if (!active || payload.event) return;
      clearTimeout(timer);
      timer = setTimeout(update, 100);
    }).then(stop => { if (active) unlisten = stop; else stop(); },
      cause => { if (active) setEventError(`Live run updates unavailable. ${String(cause)}`); });
    return () => { active = false; clearTimeout(timer); unlisten?.(); };
  }, [desktop, refresh]);

  function navigate(next: Page) { setPage(next); setActiveRun(undefined); setCheckout(undefined); setLinkedTask(undefined); main.current?.scrollTo(0, 0); }
  function selectWorkspace(id: string) { setWorkspaceId(id); localStorage.setItem('vibeops.workspace', id); navigate('overview'); }
  function openRun(run: Run) {
    setWorkspaceId(run.workspaceId); localStorage.setItem('vibeops.workspace', run.workspaceId);
    navigate(run.kind === 'agent' ? 'agents' : 'tests'); setActiveRun(run);
  }

  const newWorkspace = () => setWorkspaceDialog('new');
  const renameWorkspace = () => { if (workspace) setWorkspaceDialog(workspace); };
  const scoped = <T extends { workspaceId: string }>(items: T[]) => items.filter(item => item.workspaceId === currentId);

  let content: ReactNode;
  if (!desktop) {
    content = <><Header title="VibeOps" description="Local developer operations" />
      <section className="panel"><Empty icon={Layers3} title="Open VibeOps on your desktop"
        description="Start the native app with npm run tauri dev to access local files, Git, and process management." /></section></>;
  } else if (!data) {
    content = <section className="panel"><Empty icon={Activity} title={error ? 'Workspace data unavailable' : 'Opening VibeOps…'}
      action={error && <button type="button" className="button secondary" onClick={() => void refresh().catch(() => undefined)}>Retry</button>} /></section>;
  } else if (page === 'overview') {
    content = <Dashboard data={data} workspace={workspace} openWorkspace={selectWorkspace} navigate={navigate}
      newWorkspace={newWorkspace} renameWorkspace={renameWorkspace} openRun={openRun} />;
  } else if (!workspace && page === 'agents') {
    content = <GlobalAgents workspaces={data.workspaces} runs={data.runs} openRun={openRun} />;
  } else if (!workspace) {
    content = <><Header title={pages.find(item => item.id === page)?.name ?? ''} description="Choose a workspace to open this module." />
      <section className="panel"><Empty icon={Layers3} title="Select a workspace"
        action={<button type="button" className="button secondary" onClick={() => navigate('overview')}>Browse workspaces</button>} /></section></>;
  } else {
    const projects = scoped(data.projects);
    const folders = scoped(data.folders);
    const plans = scoped(data.plans);
    const runs = scoped(data.runs);
    const tasks = data.tasks.filter(task => plans.some(plan => plan.id === task.planId));
    const worktrees = data.worktrees.filter(tree => folders.some(folder => folder.id === tree.folderId));
    const profiles = data.profiles.filter(profile => folders.some(folder => folder.id === profile.folderId));
    const viewing = activeRun && (runs.find(run => run.id === activeRun.id) ?? activeRun);
    if (viewing) {
      const tree = worktrees.find(item => item.id === viewing.worktreeId && item.folderId === viewing.folderId);
      content = <RunDetail key={viewing.id} run={viewing} back={() => navigate(page)}
        inspectWorktree={tree ? () => { navigate('projects'); setCheckout({ folderId: tree.folderId, worktreeId: tree.id }); } : undefined} />;
    }
    else {
      switch (page) {
        case 'projects': content = <Projects workspaceId={currentId} projects={projects} folders={folders} worktrees={worktrees} checkout={checkout} refresh={refresh} />; break;
        case 'plans': content = <Plans workspaceId={currentId} plans={plans} tasks={tasks} folders={folders} refresh={refresh}
          openTask={task => { navigate('agents'); setLinkedTask(task); }} />; break;
        case 'agents': content = <Agents workspaceId={currentId} folders={folders} plans={plans} tasks={tasks}
          runs={runs.filter(run => run.kind === 'agent')} initialTask={linkedTask} refresh={refresh} openRun={openRun} />; break;
        case 'tests': content = <Tests workspaceId={currentId} folders={folders} profiles={profiles} worktrees={worktrees}
          runs={runs.filter(run => run.kind === 'test')} refresh={refresh} openRun={openRun} />; break;
        case 'releases': content = <Releases workspaceId={currentId} folders={folders} releases={scoped(data.releases)} tests={runs.filter(run => run.kind === 'test')} refresh={refresh} />; break;
        case 'integrations': content = <Integrations workspaceId={currentId} />; break;
      }
    }
  }

  return <div className="app-shell">
    <aside className="sidebar">
      <div className="brand"><img className="brand-mark" src={logoMark} alt="" aria-hidden="true" /><strong>VibeOps</strong></div>
      <div className="workspace-switch">
        <label className="nav-caption" htmlFor="workspace">Workspace</label>
        <div className="selector">
          <span className="workspace-avatar" aria-hidden="true">{workspace ? workspace.name.slice(0, 1).toUpperCase() : <Layers3 size={15} />}</span>
          <span className="selector-value" aria-hidden="true">{workspace?.name ?? 'All workspaces'}</span>
          <select id="workspace" value={currentId} disabled={!data} onChange={event => {
            if (event.target.value === '__new__') {
              event.target.value = currentId;
              newWorkspace();
              return;
            }
            selectWorkspace(event.target.value);
          }}>
            <option value="">All workspaces</option>
            {data?.workspaces.map(item => <option key={item.id} value={item.id}>{item.name}</option>)}
            <option value="__new__">+ New workspace</option>
          </select>
          <ChevronsUpDown size={15} className="selector-chevron" aria-hidden="true" />
        </div>
      </div>
      <nav className="nav-items" aria-label="Main navigation">
        {pages.filter(item => item.id !== 'integrations').map(({ id, name, icon: Icon }) =>
          <button type="button" key={id} className={page === id ? 'selected' : ''} aria-current={page === id ? 'page' : undefined} onClick={() => navigate(id)}>
            <Icon size={18} />{name}
          </button>)}
      </nav>
      <div className="sidebar-bottom">
        <nav className="nav-items" aria-label="Settings">
          <button type="button" className={page === 'integrations' ? 'selected' : ''} aria-current={page === 'integrations' ? 'page' : undefined}
            onClick={() => navigate('integrations')}><Plug2 size={18} />Integrations</button>
        </nav>
        <div className="local-indicator"><i />Local mode<span>v{appUpdate.version}</span></div>
        {appUpdate.available && <button type="button" className="update-button" onClick={() => void appUpdate.install()} disabled={appUpdate.busy}>
          {appUpdate.busy ? appUpdate.label : `Update to ${appUpdate.available.version}`}
        </button>}
        {appUpdate.error && <p className="update-error" role="alert">{appUpdate.error}</p>}
      </div>
    </aside>
    <div className="app-main">
      <div className="topbar">
        <div className="topbar-inner">
          <div className="breadcrumbs"><Layers3 size={16} /> <span>{workspace?.name ?? 'All workspaces'}</span>
            <ChevronRight size={14} /> <strong>{pages.find(item => item.id === page)?.name}</strong></div>
          {data && workspace && <div className="actions topbar-action">
            <button type="button" className="button secondary small-button" onClick={renameWorkspace}>
              <Pencil size={15} />Rename workspace
            </button>
            <button type="button" className="button secondary small-button" onClick={newWorkspace}>
              <Plus size={15} />New workspace
            </button>
          </div>}
        </div>
      </div>
      <main className="main-scroll" ref={main}>
        <div className="content" key={`${currentId}:${page}`}>
          <ErrorBox message={error || eventError} />
          {content}
        </div>
      </main>
    </div>
    {workspaceDialog && <WorkspaceForm key={workspaceDialog === 'new' ? 'new' : workspaceDialog.id}
      workspace={workspaceDialog === 'new' ? undefined : workspaceDialog}
      close={() => setWorkspaceDialog(undefined)}
      save={async item => { await refresh(); selectWorkspace(item.id); setWorkspaceDialog(undefined); }} />}
  </div>;
}

function WorkspaceForm({ workspace, close, save }: {
  workspace?: Workspace; close: () => void; save: (item: Workspace) => Promise<void>;
}) {
  const [name, setName] = useState(workspace?.name ?? '');
  const [kind, setKind] = useState(workspace?.kind ?? 'Personal');
  const action = useAction();
  const editing = !!workspace;
  return <Modal title={editing ? 'Rename workspace' : 'New workspace'} submit={editing ? 'Save changes' : 'Create workspace'}
    onClose={close} busy={action.busy} error={action.error}
    onSubmit={() => void action.run(async () => save(editing
      ? await api.renameWorkspace(workspace.id, name, kind)
      : await api.workspace(name, kind)))}>
    <Field label="Workspace name"><input required maxLength={100} value={name} onChange={event => setName(event.target.value)} placeholder="e.g. Studio North" /></Field>
    <Field label="Workspace type"><select value={kind} onChange={event => setKind(event.target.value)}>
      {['Personal', 'Company', 'Client', 'Open source', 'Other'].map(option => <option key={option}>{option}</option>)}
    </select></Field>
  </Modal>;
}

const root = document.getElementById('root');
if (!root) throw new Error('VibeOps is missing its root element.');
createRoot(root).render(<App />);
