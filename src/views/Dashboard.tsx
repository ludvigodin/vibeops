import {
  Activity, ArrowRight, Bot, ChevronRight, CircleCheck, FlaskConical, FolderGit2, FolderOpen, Layers3,
  ListTodo, Pencil, Plus, Rocket, Workflow,
} from 'lucide-react';
import type { Run, Snapshot, Workspace } from '../api';
import { ArrowLink, Badge, Empty, Header, date } from '../ui';

export type Page = 'overview' | 'projects' | 'plans' | 'agents' | 'tests' | 'releases' | 'integrations';

export function Dashboard({ data, workspace, openWorkspace, navigate, newWorkspace, renameWorkspace, openRun }: {
  data: Snapshot; workspace: Workspace | undefined; openWorkspace: (id: string) => void;
  navigate: (page: Page) => void; newWorkspace: () => void; renameWorkspace: () => void; openRun: (run: Run) => void;
}) {
  const scope = <T extends { workspaceId: string }>(items: T[]) => workspace ? items.filter(item => item.workspaceId === workspace.id) : items;
  const projects = scope(data.projects);
  const folders = scope(data.folders);
  const runs = scope(data.runs);
  const plans = scope(data.plans);
  const releases = scope(data.releases);
  const running = runs.filter(run => run.kind === 'agent' && run.status === 'running').length;
  const metrics = [
    workspace
      ? { label: 'Projects', value: projects.length, icon: FolderOpen, color: 'violet' }
      : { label: 'Workspaces', value: data.workspaces.length, icon: Layers3, color: 'violet' },
    { label: 'Git repositories', value: folders.filter(folder => folder.isGit).length, icon: FolderGit2, color: 'blue' },
    { label: 'Active agents', value: running, icon: Bot, color: 'green' },
    { label: 'Open plans', value: plans.filter(plan => plan.status !== 'done').length, icon: ListTodo, color: 'amber' },
  ];
  const firstWorkspace = data.workspaces.length === 0;
  if (firstWorkspace) return <>
    <Header title="Operations overview" description="Track repositories, plans, and agent activity across every workspace." />
    <section className="welcome" aria-labelledby="welcome-title">
      <div className="welcome-body">
        <span className="welcome-mark"><Workflow size={21} /></span>
        <h2 id="welcome-title">Set up your first workspace</h2>
        <p>Group existing repositories and folders by company, client, or personal project, wherever they live on disk.</p>
        <button type="button" className="button primary" onClick={newWorkspace}>Create workspace<ArrowRight size={16} /></button>
      </div>
      <div aria-hidden="true" className="welcome-art">
        <div className="art-grid" />
        <div className="art-node node-main"><Layers3 size={30} /></div>
        <div className="art-node node-code"><FolderGit2 size={21} /></div>
        <div className="art-node node-bot"><Bot size={21} /></div>
        <div className="art-node node-check"><CircleCheck size={19} /></div>
        <span className="art-line line-top" /><span className="art-line line-bottom" /><span className="art-line line-left" />
      </div>
    </section>
  </>;

  return <>
    <Header title={workspace ? workspace.name : 'Operations overview'}
      description={workspace ? 'Projects, agent sessions, and release activity for this workspace.' : 'Track repositories, plans, and agent activity across every workspace.'}
      actions={<>
        {workspace && <button type="button" className="icon-button" aria-label="Rename workspace" onClick={renameWorkspace}><Pencil size={16} /></button>}
        <button type="button" className="button primary" onClick={workspace ? () => navigate('projects') : newWorkspace}>
          {workspace ? <FolderOpen size={16} /> : <Plus size={18} />}{workspace ? 'Open projects' : 'New workspace'}
        </button>
      </>} />
    <section className="metrics" aria-label="Workspace metrics">
      {metrics.map(({ label, value, icon: Icon, color }) => <section className="metric panel" key={label}>
        <div className="metric-value"><span>{label}</span><strong>{value}</strong></div>
        <span className={`tile metric-icon ${color}`}><Icon size={18} /></span>
      </section>)}
    </section>
    <div className="dashboard-grid">
      <section className="panel">
        <div className="panel-heading"><h2><Layers3 size={17} />{workspace ? 'Projects' : 'Your workspaces'}</h2>
          {workspace && projects.length > 0 && <ArrowLink onClick={() => navigate('projects')}>View all</ArrowLink>}
        </div>
        {workspace ? folders.length === 0
          ? <Empty icon={FolderOpen} title="No folders yet" description="Select a local folder. Its name becomes the project and Git metadata is read from disk." action={<ArrowLink onClick={() => navigate('projects')}>Go to projects</ArrowLink>} />
          : folders.slice(0, 6).map(folder => {
            const project = projects.find(item => item.id === folder.projectId);
            return <button type="button" key={folder.id} className="list-row row-button" onClick={() => navigate('projects')}>
              <span className={`tile small ${folder.isGit ? 'violet' : 'blue'}`}>{folder.isGit ? <FolderGit2 size={17} /> : <FolderOpen size={17} />}</span>
              <span className="row-label"><strong>{project?.name ?? folder.name}</strong><small className="mono path">{folder.path}</small></span><ChevronRight size={16} />
            </button>;
          })
          : data.workspaces.map(item => <button type="button" key={item.id} className="list-row row-button" onClick={() => openWorkspace(item.id)}>
              <span className="workspace-avatar">{item.name.slice(0, 1).toUpperCase()}</span>
              <span className="row-label"><strong>{item.name}</strong><small>{item.kind} · {count(projects.filter(project => project.workspaceId === item.id).length, 'project')}</small></span>
              <ChevronRight size={16} />
            </button>)}
      </section>
      <section className="panel">
        <div className="panel-heading"><h2><Activity size={17} />Recent activity</h2></div>
        {runs.length === 0
          ? <Empty icon={Activity} title="No runs yet" description="Agent sessions and Playwright runs will appear here." />
          : runs.slice(0, 6).map(run => <button type="button" key={run.id} className="list-row row-button" onClick={() => openRun(run)}>
            <span className={`tile small ${run.kind === 'agent' ? 'violet' : 'blue'}`}>
              {run.kind === 'agent' ? <Bot size={17} /> : <FlaskConical size={17} />}
            </span>
            <span className="row-label"><strong>{run.title}</strong><small>{date(run.startedAt)}{!workspace && ` · ${data.workspaces.find(item => item.id === run.workspaceId)?.name ?? ''}`}</small></span>
            <Badge status={run.status} label={run.kind === 'agent' && run.status === 'succeeded' ? 'Completed' : undefined} />
          </button>)}
      </section>
    </div>
    {workspace && releases.length > 0 && <section className="panel spaced">
      <div className="panel-heading"><h2><Rocket size={17} />Release manifests</h2><ArrowLink onClick={() => navigate('releases')}>View all</ArrowLink></div>
      {releases.slice(0, 3).map(release => <button type="button" className="list-row row-button" key={release.id} onClick={() => navigate('releases')}>
        <span className="row-label"><strong>{release.name}</strong><small>{count(release.pins.length, 'pinned repository', 'pinned repositories')}</small></span>
        <Badge status={release.productionApprovedAt ? 'ready' : 'todo'} label={release.productionApprovedAt ? 'Production approved' : 'Awaiting approval'} />
      </button>)}
    </section>}
  </>;
}

function count(value: number, singular: string, plural = `${singular}s`) {
  return `${value} ${value === 1 ? singular : plural}`;
}
