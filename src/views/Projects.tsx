import { open } from '@tauri-apps/plugin-dialog';
import { ArrowDownToLine, ArrowLeft, ChevronRight, FileDiff, FolderGit2, FolderOpen, GitBranch, GitMerge, Pencil, Plus, RefreshCw, Terminal } from 'lucide-react';
import { useEffect, useId, useState } from 'react';
import { api, type DiffMode, type Folder, type GitStatus, type GitText, type MergePreview, type Project, type PushReview, type Worktree } from '../api';
import { Badge, Empty, ErrorBox, Field, Header, Modal, short, useAction } from '../ui';

export function Projects({ workspaceId, projects, folders, worktrees, checkout, refresh }: {
  workspaceId: string; projects: Project[]; folders: Folder[]; worktrees: Worktree[];
  checkout?: { folderId: string; worktreeId: string }; refresh: () => Promise<void>;
}) {
  const [dialog, setDialog] = useState<'project' | { kind: 'folder' | 'rename'; project: Project }>();
  const [mergeCenter, setMergeCenter] = useState(false);
  const [selected, setSelected] = useState(() => folders.find(folder => folder.id === checkout?.folderId));
  if (selected) return <Repository key={selected.id} folder={selected}
    worktrees={worktrees.filter(tree => tree.folderId === selected.id)} initialWorktreeId={checkout?.folderId === selected.id ? checkout.worktreeId : undefined} back={() => setSelected(undefined)} refresh={refresh} />;
  const repositories = folders.filter(folder => folder.isGit);
  if (mergeCenter) return <MergeCenter workspaceId={workspaceId} folders={repositories} back={() => setMergeCenter(false)} />;

  return <>
    <Header title="Projects" description="Connect existing repositories and folders to this workspace."
      actions={<><button type="button" className="button secondary" disabled={!repositories.length} onClick={() => setMergeCenter(true)}><GitMerge size={17} />Merge center</button>
        <button type="button" className="button primary" onClick={() => setDialog('project')}><Plus size={17} />New project</button></>} />
    {!projects.length
      ? <section className="panel"><Empty icon={FolderOpen} title="Add your first project" description="A project can contain multiple Git repositories and ordinary folders."
        action={<button type="button" className="button secondary" onClick={() => setDialog('project')}><Plus size={16} />Create project</button>} /></section>
      : <div className="stack">{projects.map(project => {
        const entries = folders.filter(folder => folder.projectId === project.id);
        return <section className="panel" key={project.id}>
          <div className="panel-heading"><h2><FolderOpen size={18} />{project.name}</h2>
            <div className="actions">
              <button type="button" className="button secondary small-button" onClick={() => setDialog({ kind: 'rename', project })}>
                <Pencil size={15} />Rename project
              </button>
              <button type="button" className="button secondary small-button" onClick={() => setDialog({ kind: 'folder', project })}>
                <Plus size={16} />Add folder
              </button>
            </div>
          </div>
          {!entries.length ? <p className="row-note">No folders registered.</p> : entries.map(folder => {
            const contents = <><span className={`tile small ${folder.isGit ? 'violet' : 'blue'}`}>{folder.isGit ? <FolderGit2 size={17} /> : <FolderOpen size={17} />}</span>
              <span className="row-label"><strong>{folder.name}</strong><small className="mono path">{folder.path}</small></span>
              <span className="tag">{folder.isGit ? 'Git repository' : 'Folder'}</span>{folder.isGit && <ChevronRight size={16} />}</>;
            return folder.isGit
              ? <button type="button" className="list-row row-button" key={folder.id} onClick={() => setSelected(folder)}>{contents}</button>
              : <div className="list-row" key={folder.id}>{contents}</div>;
          })}
        </section>;
      })}</div>}
    {dialog === 'project' && <ProjectForm workspaceId={workspaceId} close={() => setDialog(undefined)}
      saved={async project => { await refresh(); setDialog({ kind: 'folder', project }); }} />}
    {dialog && dialog !== 'project' && dialog.kind === 'rename' && <ProjectForm
      key={dialog.project.id} workspaceId={workspaceId} project={dialog.project} close={() => setDialog(undefined)}
      saved={async () => { await refresh(); setDialog(undefined); }} />}
    {dialog && dialog !== 'project' && dialog.kind === 'folder' && <FolderForm project={dialog.project} close={() => setDialog(undefined)}
      saved={async () => { await refresh(); setDialog(undefined); }} />}
  </>;
}

function MergeCenter({ workspaceId, folders, back }: { workspaceId: string; folders: Folder[]; back: () => void }) {
  const [revisions, setRevisions] = useState<Record<string, { base: string; incoming: string }>>({});
  const [results, setResults] = useState<Record<string, { preview?: MergePreview; error?: string }>>({});
  const action = useAction();
  const selection = folders.filter(folder => revisions[folder.id]?.incoming.trim());
  return <>
    <button type="button" className="text-button back" onClick={back}><ArrowLeft size={16} />Projects</button>
    <Header title="Merge center" description="Enter incoming revisions for the repositories you want to check." />
    <form className="stack" onSubmit={event => {
      event.preventDefault();
      void action.run(async () => {
        setResults({});
        const previews = await Promise.all(selection.map(async folder => {
          const { base, incoming } = revisions[folder.id];
          try { return [folder.id, { preview: await api.merge(workspaceId, folder.id, base, incoming, null) }] as const; }
          catch (cause) { return [folder.id, { error: String(cause) }] as const; }
        }));
        setResults(Object.fromEntries(previews));
      });
    }}>
      {folders.map(folder => {
        const value = revisions[folder.id] ?? { base: 'HEAD', incoming: '' };
        const result = results[folder.id];
        function update(field: 'base' | 'incoming', revision: string) {
          setRevisions(current => ({ ...current, [folder.id]: { ...value, [field]: revision } }));
          setResults({});
        }
        return <section className="panel" key={folder.id}>
          <div className="panel-heading"><h2>{folder.name}</h2></div>
          <div className="panel-body stack">
            <div className="form-grid">
              <Field label="Base revision"><input value={value.base} disabled={action.busy} onChange={event => update('base', event.target.value)} /></Field>
              <Field label="Incoming revision"><input value={value.incoming} disabled={action.busy} onChange={event => update('incoming', event.target.value)} /></Field>
            </div>
            <ErrorBox message={result?.error} />
            {result?.preview && <div className="feedback"><div>
              <Badge status={result.preview.clean ? 'ready' : 'blocked'} label={result.preview.clean ? 'No merge conflicts' : 'Merge conflicts'} />
              <p><code>{short(result.preview.base)} ← {short(result.preview.incoming)}</code></p>
              {result.preview.text && <pre>{result.preview.text}</pre>}
            </div></div>}
          </div>
        </section>;
      })}
      <button type="submit" className="button primary" disabled={action.busy || !selection.length || selection.some(folder => !revisions[folder.id].base.trim())}>Preview selected merges</button>
    </form>
  </>;
}

function ProjectForm({ workspaceId, project, close, saved }: {
  workspaceId: string; project?: Project; close: () => void; saved: (project: Project) => Promise<void>;
}) {
  const [name, setName] = useState(project?.name ?? '');
  const action = useAction();
  const editing = !!project;
  return <Modal title={editing ? 'Rename project' : 'New project'} submit={editing ? 'Save changes' : 'Create project'}
    onClose={close} busy={action.busy} error={action.error}
    onSubmit={() => void action.run(async () => saved(editing
      ? await api.renameProject(workspaceId, project.id, name)
      : await api.project(workspaceId, name)))}>
    <Field label="Project name"><input required value={name} onChange={event => setName(event.target.value)} placeholder="e.g. Customer portal" maxLength={100} /></Field>
  </Modal>;
}

function FolderForm({ project, close, saved }: { project: Project; close: () => void; saved: () => Promise<void> }) {
  const [path, setPath] = useState('');
  const [name, setName] = useState('');
  const [pickerError, setPickerError] = useState('');
  const action = useAction();
  async function pick() {
    setPickerError('');
    try {
      const result = await open({ title: 'Choose a project folder', directory: true, multiple: false });
      if (result) setPath(result);
    } catch (cause) { setPickerError(String(cause)); }
  }
  return <Modal title={`Add folder to ${project.name}`} submit="Register folder" onClose={close} busy={action.busy}
    error={action.error || pickerError} onSubmit={() => void action.run(async () => {
      await api.folder(project.workspaceId, project.id, path, name); await saved();
    })}>
    <Field label="Folder path" hint="Use an absolute path. Git repositories are detected at their root."
      action={<button type="button" className="button secondary" onClick={() => void pick()}><FolderOpen size={16} />Browse</button>}>
      <input required value={path} onChange={event => setPath(event.target.value)} placeholder="/Users/you/projects/repo" />
    </Field>
    <Field label="Display name (optional)"><input value={name} onChange={event => setName(event.target.value)} maxLength={150} /></Field>
  </Modal>;
}

function Repository({ folder, worktrees, initialWorktreeId, back, refresh }: {
  folder: Folder; worktrees: Worktree[]; initialWorktreeId?: string; back: () => void; refresh: () => Promise<void>;
}) {
  const [worktreeId, setWorktreeId] = useState(initialWorktreeId ?? '');
  const activeTree = worktrees.find(tree => tree.id === worktreeId);
  return <>
    <button type="button" className="text-button back" onClick={back}><ArrowLeft size={16} />Projects</button>
    <Header title={folder.name} description={<code className="header-path">{activeTree?.path ?? folder.path}</code>} />
    {worktrees.length > 0 && <section className="checkout-selector">
      <Field label="Checkout to inspect">
        <select value={worktreeId} onChange={event => setWorktreeId(event.target.value)}>
          <option value="">Registered checkout</option>
          {worktrees.map(tree => <option key={tree.id} value={tree.id}>Worktree · {short(tree.commit)} · {tree.id.slice(0, 6)}</option>)}
          {worktreeId && !activeTree && <option value={worktreeId}>Unavailable worktree</option>}
        </select>
      </Field>
    </section>}
    <Checkout key={worktreeId} folder={folder} worktreeId={worktreeId || null}
      worktrees={worktrees} inspect={setWorktreeId} refresh={refresh} />
  </>;
}

function Checkout({ folder, worktreeId, worktrees, inspect, refresh }: {
  folder: Folder; worktreeId: string | null; worktrees: Worktree[]; inspect: (id: string) => void; refresh: () => Promise<void>;
}) {
  const [status, setStatus] = useState<GitStatus>();
  const [loadError, setLoadError] = useState('');
  const [remote, setRemote] = useState('');
  const [mode, setMode] = useState<DiffMode>('working');
  const [base, setBase] = useState('HEAD');
  const [incoming, setIncoming] = useState('');
  const [reference, setRef] = useState('HEAD');
  const [diff, setDiff] = useState<GitText>();
  const [preview, setPreview] = useState<MergePreview>();
  const [history, setHistory] = useState<GitText>();
  const [branchName, setBranchName] = useState('');
  const [branchMode, setBranchMode] = useState<'switch' | 'create'>('switch');
  const [pushTarget, setPushTarget] = useState('');
  const [review, setReview] = useState<PushReview>();
  const [remove, setRemove] = useState(false);
  const [note, setNote] = useState('');
  const action = useAction();
  const branchList = useId();
  const { workspaceId, id } = folder;

  useEffect(() => {
    let current = true;
    api.gitStatus(workspaceId, id, worktreeId).then(value => {
      if (current) { setStatus(value); setRemote(value.remotes[0] ?? ''); }
    }, cause => { if (current) setLoadError(String(cause)); });
    return () => { current = false; };
  }, [workspaceId, id, worktreeId]);

  async function reload() {
    const value = await api.gitStatus(workspaceId, id, worktreeId);
    setStatus(value);
    setLoadError('');
    setRemote(old => value.remotes.includes(old) ? old : value.remotes[0] ?? '');
    setDiff(undefined);
    setPreview(undefined);
    setHistory(undefined);
    setReview(undefined);
  }

  return <>
    <ErrorBox message={action.error || loadError} />
    {note && <p className="feedback success" role="status">{note}</p>}
    {!status && (loadError
      ? <button type="button" className="button secondary" disabled={action.busy} onClick={() => void action.run(reload)}><RefreshCw size={16} />Retry status</button>
      : <p className="muted-text" role="status">Reading local Git status…</p>)}
    {status && <>
      <section className="panel">
        <div className="panel-heading"><h2><GitBranch size={18} />Working tree</h2><div className="actions">
          <Badge status={status.changes.length ? 'in_progress' : 'ready'} label={status.changes.length ? `${status.changes.length} changes` : 'Clean'} />
          <button type="button" className="button secondary small-button" disabled={action.busy} onClick={() => void action.run(reload)}><RefreshCw size={14} />Refresh status</button>
        </div></div>
        <div className="panel-body stack">
          <div className="git-summary">
            <div><small>Branch</small><strong>{status.branch}</strong></div>
            <div><small>Commit</small><code title={status.commit ?? undefined}>{status.commit ? short(status.commit) : 'No commits yet'}</code></div>
            <div><small>Upstream</small><strong>{status.upstream ? `${status.upstream} · ↑${status.ahead} ↓${status.behind}` : 'None configured'}</strong></div>
          </div>
          {!worktreeId && !!status.remotes.length && <div className="inline-form">
            <Field label="Remote"><select value={remote} onChange={event => setRemote(event.target.value)}>{status.remotes.map(name => <option key={name}>{name}</option>)}</select></Field>
            <button type="button" className="button secondary" disabled={action.busy || !remote} onClick={() => void action.run(async () => {
              setNote(''); await api.fetch(workspaceId, id, remote); setNote(`Fetched branches from ${remote}.`); await reload();
            })}><ArrowDownToLine size={16} />Fetch remote</button>
            <button type="button" className="button secondary" disabled={action.busy || !status.upstream || !!status.changes.length} onClick={() => void action.run(async () => {
              setNote(''); await api.pull(workspaceId, id); await reload(); setNote('Fast-forward pull completed.');
            })}>Pull fast-forward</button>
          </div>}
          {!!status.changes.length && <details open><summary>Changed files</summary>
            <ul className="file-list">{status.changes.map(change => <li key={change.path}>
              <code>{change.code}</code><span>{change.originalPath ? `${change.originalPath} → ` : ''}{change.path}</span>
            </li>)}</ul>
          </details>}
          <details><summary>Local and remote branches ({status.branches.length})</summary>
            <ul className="file-list">{status.branches.map(branch => <li key={branch}>{branch}</li>)}</ul>
          </details>
          {!worktreeId && status.commit && <details><summary>Manage branches and push</summary>
            <div className="stack">
              <div className="inline-form">
                <Field label="Branch operation"><select value={branchMode} onChange={event => setBranchMode(event.target.value === 'create' ? 'create' : 'switch')}>
                  <option value="switch">Switch</option><option value="create">Create and switch</option>
                </select></Field>
                <Field label="Local branch"><input value={branchName} onChange={event => setBranchName(event.target.value)} /></Field>
                <button type="button" className="button secondary" disabled={action.busy || !branchName.trim() || !!status.changes.length}
                  onClick={() => void action.run(async () => {
                    setNote(''); await api.switchBranch(workspaceId, id, branchName, branchMode === 'create' ? status.commit : null); await reload();
                  })}>{branchMode === 'create' ? 'Create branch' : 'Switch branch'}</button>
              </div>
              {!!remote && <div className="inline-form">
                <Field label="Destination branch"><input placeholder={status.branch} value={pushTarget} onChange={event => setPushTarget(event.target.value)} /></Field>
                <button type="button" className="button secondary" disabled={action.busy || (!pushTarget.trim() && status.branch === '(detached)')}
                  onClick={() => void action.run(async () => { setReview(await api.reviewPush(workspaceId, id, remote, pushTarget || status.branch)); })}>Review push</button>
              </div>}
            </div>
          </details>}
          {status.commit && <div className="inline-form">
            <button type="button" className="button secondary" disabled={action.busy}
              onClick={() => void action.run(async () => setHistory(await api.history(workspaceId, id, worktreeId, 'HEAD')))}>Show commit history</button>
          </div>}
          {history && <pre className="code-output">{history.text}{history.truncated && '\n[Output truncated]'}</pre>}
        </div>
      </section>
      <datalist id={branchList}>{status.branches.map(branch => <option key={branch} value={branch} />)}</datalist>
      <div className="dashboard-grid equal spaced">
        <section className="panel">
          <div className="panel-heading"><h2><FileDiff size={18} />Diff & merge preview</h2></div>
          <div className="panel-body stack">
            <div className="form-grid">
              <Field label="Base revision"><input disabled={action.busy} value={base} list={branchList} onChange={event => { setBase(event.target.value); setPreview(undefined); setDiff(undefined); }} /></Field>
              <Field label="Incoming revision"><input disabled={action.busy} value={incoming} list={branchList} placeholder="branch or commit" onChange={event => { setIncoming(event.target.value); setPreview(undefined); setDiff(undefined); }} /></Field>
            </div>
            <div className="inline-form">
              <Field label="Diff source"><select disabled={action.busy} value={mode} onChange={event => { setMode(event.target.value as DiffMode); setDiff(undefined); }}>
                <option value="working">Working changes</option><option value="staged">Staged changes</option><option value="compare">Compare revisions</option>
              </select></Field>
              <button type="button" className="button secondary" disabled={action.busy || (mode === 'compare' && (!base || !incoming))}
                onClick={() => void action.run(async () => { setDiff(undefined); setDiff(await api.gitDiff(workspaceId, id, { mode, base, incoming, worktreeId })); })}>Show diff</button>
            </div>
            <button type="button" className="button secondary" disabled={action.busy || !base || !incoming} onClick={() => void action.run(async () => {
              setPreview(undefined); setPreview(await api.merge(workspaceId, id, base, incoming, worktreeId));
            })}><GitMerge size={16} />Preview merge</button>
            {preview && <div className="feedback">
              <div><Badge status={preview.clean ? 'ready' : 'blocked'} label={preview.clean ? 'No merge conflicts' : 'Merge conflicts'} />
                <p><code>{short(preview.base)} ← {short(preview.incoming)}</code></p>{preview.text && <pre>{preview.text}</pre>}</div>
            </div>}
          </div>
        </section>
        <section className="panel">
          <div className="panel-heading"><h2><Terminal size={18} />Worktrees</h2></div>
          <div className="panel-body stack">
            <p className="muted-text">Create a detached checkout for experiments and local runs.</p>
            <div className="inline-form">
              <Field label="Revision"><input value={reference} list={branchList} onChange={event => setRef(event.target.value)} /></Field>
              <button type="button" className="button secondary" disabled={action.busy || !reference || !status.commit} onClick={() => void action.run(async () => {
                const tree = await api.worktree(workspaceId, id, reference); await refresh(); inspect(tree.id);
              })}><Plus size={16} />Create worktree</button>
            </div>
            {worktrees.map(tree => <button type="button" key={tree.id} className="list-row row-button inset" disabled={worktreeId === tree.id}
              onClick={() => inspect(tree.id)}>
              <span className="row-label"><code>{short(tree.commit)}</code><small className="path">{tree.path}</small></span><ChevronRight size={16} />
            </button>)}
            {worktreeId && <button type="button" className="button secondary" onClick={() => setRemove(true)}>Remove selected worktree</button>}
          </div>
        </section>
      </div>
      {diff && <section className="panel spaced">
        <div className="panel-heading"><h2><FileDiff size={18} />Diff output</h2>{diff.truncated && <span className="tag">Truncated</span>}</div>
        <pre className="code-output">{diff.text || 'No tracked changes for this diff.'}</pre>
      </section>}
    </>}
    {review && <Modal title="Approve push" submit="Push commit" busy={action.busy} error={action.error} onClose={() => setReview(undefined)}
      onSubmit={() => void action.run(async () => {
        await api.push(workspaceId, id, review); setReview(undefined); setNote('Push completed.'); await reload();
      })}>
      <p>Push <code>{review.commit}</code> to <code>{review.destination}</code>, branch <code>{review.branch}</code>.</p>
    </Modal>}
    {remove && worktreeId && <Modal title="Remove worktree" submit="Remove worktree" busy={action.busy} error={action.error} onClose={() => setRemove(false)}
      onSubmit={() => void action.run(async () => {
        await api.removeWorktree(workspaceId, id, worktreeId); await refresh(); inspect('');
      })}>
      <p>Remove <code>{worktrees.find(tree => tree.id === worktreeId)?.path}</code> from disk. Git will reject removal if the checkout contains files or changes that need to be kept.</p>
    </Modal>}
  </>;
}
