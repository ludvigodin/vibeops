import { ArrowLeft, ChevronRight, ClipboardCheck, Cloud, KeyRound, Plus, Rocket } from 'lucide-react';
import { useEffect, useState } from 'react';
import { api, type CiPreview, type Dispatch, type Environment, type StagingInput, type Folder, type Pin, type Provider, type Release, type Run, type WorkflowRequest } from '../api';
import { Badge, Empty, ErrorBox, Field, Header, Modal, date, useAction } from '../ui';

const providers: [Provider, string][] = [['github_actions', 'GitHub Actions'], ['vercel', 'Vercel'], ['supabase', 'Supabase']];

export function Releases({ workspaceId, folders, releases, tests, refresh }: {
  workspaceId: string; folders: Folder[]; releases: Release[]; tests: Run[]; refresh: () => Promise<void>;
}) {
  const [creating, setCreating] = useState(false);
  const [selected, setSelected] = useState('');
  const release = releases.find(item => item.id === selected);
  const repositories = folders.filter(folder => folder.isGit);
  return release
    ? <ReleaseDetail key={release.id} release={release} repositories={repositories} tests={tests} back={() => setSelected('')} refresh={refresh} />
    : <>
      <Header title="Releases" description="Pin exact commits across repositories and record environment approvals."
        actions={<button type="button" className="button primary" disabled={!repositories.length} onClick={() => setCreating(true)}><Plus size={17} />New manifest</button>} />
      <section className="panel">
        <div className="panel-heading"><h2><Rocket size={18} />Release manifests</h2></div>
        {!releases.length
          ? <Empty icon={Rocket} title="No manifests yet" description={repositories.length ? 'Select the repository commits that belong in your first release.' : 'Register a Git repository before creating a release manifest.'} />
          : releases.map(item => <button type="button" key={item.id} className="list-row row-button" onClick={() => setSelected(item.id)}>
            <span className="tile small violet"><Rocket size={16} /></span>
            <span className="row-label"><strong>{item.name}</strong><small>{date(item.createdAt)} · {item.pins.length} pinned repositories</small></span>
            <Badge status={item.productionApprovedAt ? 'ready' : item.stagingApprovedAt ? 'in_progress' : 'todo'}
              label={item.productionApprovedAt ? 'Production approved' : item.stagingApprovedAt ? 'Staging approved' : 'Awaiting approval'} />
            <ChevronRight size={16} />
          </button>)}
      </section>
      {creating && <ReleaseForm workspaceId={workspaceId} folders={repositories} close={() => setCreating(false)}
        saved={async item => { await refresh(); setSelected(item.id); setCreating(false); }} />}
    </>;
}

function ReleaseForm({ workspaceId, folders, close, saved }: {
  workspaceId: string; folders: Folder[]; close: () => void; saved: (item: Release) => Promise<void>;
}) {
  const [name, setName] = useState('');
  const [selected, setSelected] = useState<Record<string, string>>({});
  const [requireTests, setRequireTests] = useState(false);
  const action = useAction();
  const pins: Pin[] = Object.entries(selected).map(([folderId, commit]) => ({ folderId, commit }));
  return <Modal title="New release manifest" submit="Pin commits" onClose={close} busy={action.busy} error={action.error}
    disabled={!pins.length} onSubmit={() => void action.run(async () => saved(await api.release(workspaceId, name, pins, requireTests)))}>
    <Field label="Manifest name"><input required value={name} onChange={event => setName(event.target.value)} placeholder="e.g. v1.2.0" maxLength={100} /></Field>
    <p className="muted-text">Select repositories and enter a local branch, tag, or commit for each. The app resolves each revision to an immutable commit ID.</p>
    <label className="check"><input type="checkbox" checked={requireTests} onChange={event => setRequireTests(event.target.checked)} />
      Require a clean passing Playwright run on each pinned commit
    </label>
    {folders.map(folder => <div key={folder.id} className="inset">
      <label className="check"><input type="checkbox" checked={folder.id in selected} onChange={event => {
        if (event.target.checked) { setSelected(previous => ({ ...previous, [folder.id]: 'HEAD' })); return; }
        setSelected(previous => Object.fromEntries(Object.entries(previous).filter(([id]) => id !== folder.id)));
      }} />{folder.name}</label>
      <small className="path">{folder.path}</small>
      {folder.id in selected && <Field label={`Revision for ${folder.name}`}><input required value={selected[folder.id]} onChange={event =>
        setSelected(previous => ({ ...previous, [folder.id]: event.target.value }))} /></Field>}
    </div>)}
  </Modal>;
}

function ReleaseDetail({ release, repositories, tests, back, refresh }: {
  release: Release; repositories: Folder[]; tests: Run[]; back: () => void; refresh: () => Promise<void>;
}) {
  const [step, setStep] = useState<'staging' | 'evidence' | 'production'>();
  const [evidence, setEvidence] = useState('');
  const action = useAction();
  const [readiness, setReadiness] = useState<{ fingerprint: string; missing: Pin[] }>();
  const [readinessError, setReadinessError] = useState('');
  const fingerprint = [
    release.id,
    release.requireTests ? '1' : '0',
    ...tests
      .filter(test => test.report?.verifiedCommit)
      .map(test => `${test.id}:${test.report?.verifiedCommit}`)
      .sort(),
  ].join('|');
  const { workspaceId, id, requireTests } = release;
  useEffect(() => {
    if (!requireTests) return;
    let active = true;
    api.readiness(workspaceId, id).then(
      result => { if (active) { setReadiness({ fingerprint, missing: result }); setReadinessError(''); } },
      error => { if (active) setReadinessError(String(error)); },
    );
    return () => { active = false; };
  }, [workspaceId, id, requireTests, fingerprint]);
  const missing = readiness?.fingerprint === fingerprint ? readiness.missing : undefined;
  const ready = !requireTests || missing?.length === 0;
  return <>
    <button type="button" className="text-button back" onClick={back}><ArrowLeft size={16} />Releases</button>
    <Header title={release.name} description={`Manifest created ${date(release.createdAt)}`} />
    <div className="dashboard-grid equal">
      <section className="panel">
        <div className="panel-heading"><h2><Rocket size={17} />Pinned repositories</h2></div>
        {release.pins.map(pin => <div className="list-row" key={pin.folderId}>
          <div className="row-label"><strong>{repositories.find(folder => folder.id === pin.folderId)?.name ?? pin.folderId}</strong>
            <small className="mono selectable">{pin.commit}</small></div>
        </div>)}
      </section>
      <section className="panel">
        <div className="panel-heading"><h2><ClipboardCheck size={17} />Readiness and approvals</h2></div>
        <div className="panel-body stack">
          <ErrorBox message={readinessError} />
          {requireTests && <div className="inset stack">
            <div className="split"><strong>Playwright gate</strong><Badge status={ready ? 'ready' : 'blocked'}
              label={ready ? 'Verified' : 'Pending'} /></div>
            {missing?.map(pin => <small key={pin.folderId}>{repositories.find(folder => folder.id === pin.folderId)?.name ?? pin.folderId} needs a run at {pin.commit.slice(0, 9)}</small>)}
          </div>}
          <div className="inset stack">
            <div className="split"><strong>Staging</strong><Badge status={release.stagingApprovedAt ? 'ready' : 'todo'}
              label={release.stagingApprovedAt ? 'Approved' : 'Awaiting approval'} /></div>
            {release.stagingApprovedAt
              ? <small>{date(release.stagingApprovedAt)}</small>
              : <button type="button" className="button secondary" disabled={!ready} onClick={() => setStep('staging')}>Review staging approval</button>}
            {release.stagingEvidence && <p className="evidence">{release.stagingEvidence}</p>}
            {release.stagingApprovedAt && !release.productionApprovedAt && <button type="button" className="button secondary" onClick={() => {
              setEvidence(release.stagingEvidence ?? ''); setStep('evidence');
            }}>{release.stagingEvidence ? 'Edit staging verification' : 'Record staging verification'}</button>}
          </div>
          <div className="inset stack">
            <div className="split"><strong>Production</strong><Badge status={release.productionApprovedAt ? 'ready' : release.stagingEvidence ? 'in_progress' : 'blocked'}
              label={release.productionApprovedAt ? 'Approved' : release.stagingEvidence ? 'Ready for review' : 'Needs staging evidence'} /></div>
            {release.productionApprovedAt && <small>{date(release.productionApprovedAt)}</small>}
            {release.stagingEvidence && !release.productionApprovedAt &&
              <button type="button" className="button secondary" onClick={() => setStep('production')}>Review production approval</button>}
          </div>
        </div>
      </section>
    </div>
    <Preview key={`${release.stagingApprovedAt}-${release.productionApprovedAt}`} release={release} />
    {step && <Modal title={step === 'evidence' ? 'Record staging verification' : `Approve ${step}`}
      submit={step === 'evidence' ? 'Save verification' : 'Record approval'} onClose={() => setStep(undefined)} busy={action.busy} error={action.error}
      onSubmit={() => void action.run(async () => { await api.approve(release.workspaceId, release.id, step, evidence); await refresh(); setStep(undefined); })}>
      {step === 'evidence'
        ? <Field label="Staging verification evidence" hint="Record the checks you ran against this manifest, plus a run ID or reference if available.">
          <textarea required rows={5} value={evidence} onChange={event => setEvidence(event.target.value)} maxLength={2000} />
        </Field>
        : <p>Record your {step} approval for <strong>{release.name}</strong>. This is a local sign-off. This approval is saved locally. Any staging dispatch requires a separate confirmation.</p>}
    </Modal>}
  </>;
}

function Preview({ release }: { release: Release }) {
  const [provider, setProvider] = useState<Provider>('github_actions');
  const [environment, setEnvironment] = useState<Environment>('staging');
  const [target, setTarget] = useState('');
  const [workflow, setWorkflow] = useState('');
  const [workflowRef, setWorkflowRef] = useState('main');
  const [preview, setPreview] = useState<WorkflowRequest | CiPreview>();
  const [reviewed, setReviewed] = useState<StagingInput>();
  const [confirming, setConfirming] = useState(false);
  const [dispatches, setDispatches] = useState<Dispatch[]>([]);
  const [historyError, setHistoryError] = useState('');
  const action = useAction();
  const sending = useAction();
  const checking = useAction();
  const { workspaceId, id } = release;
  useEffect(() => {
    let current = true;
    api.dispatches(workspaceId, id).then(
      items => { if (current) setDispatches(items); },
      cause => { if (current) setHistoryError(String(cause)); },
    );
    return () => { current = false; };
  }, [workspaceId, id]);
  const reset = () => { setPreview(undefined); setReviewed(undefined); };
  return <section className="panel spaced">
    <div className="panel-heading"><h2><Cloud size={17} />Remote CI</h2><span className="tag">{environment === 'staging' ? 'Staging dispatch' : 'Production preview'}</span></div>
    <form className="panel-body stack" onSubmit={event => {
      event.preventDefault();
      void action.run(async () => {
        reset();
        if (environment === 'staging') {
          const input = { provider, target, workflow, workflowRef };
          setPreview(await api.workflowPreview(workspaceId, id, input)); setReviewed(input);
        } else {
          setPreview(await api.preview(workspaceId, id, provider, environment, target));
        }
      });
    }}>
      <p className="muted-text">GitHub Actions receives the staging manifest. A workflow you configure can handle GitHub jobs, Vercel deployments, or Supabase changes.</p>
      <div className="form-grid three">
        <ProviderSelect value={provider} onChange={value => { setProvider(value); reset(); }} />
        <EnvironmentSelect value={environment} onChange={value => { setEnvironment(value); reset(); }} />
        <Field label="Target identifier"><input required placeholder={provider === 'github_actions' ? 'owner/repo' : 'project-identifier'}
          value={target} onChange={event => { setTarget(event.target.value); reset(); }} /></Field>
      </div>
      {environment === 'staging' && <div className="form-grid">
        <Field label="GitHub workflow" hint="Use an approved workflow with the VibeOps workflow_dispatch inputs.">
          <input required placeholder="owner/repo/staging.yml" value={workflow} onChange={event => { setWorkflow(event.target.value); reset(); }} />
        </Field>
        <Field label="Workflow branch or tag"><input required value={workflowRef} onChange={event => { setWorkflowRef(event.target.value); reset(); }} /></Field>
      </div>}
      <ErrorBox message={action.error || historyError} />
      <div className="actions">
        <button type="submit" className="button secondary" disabled={action.busy}>Preview request</button>
        {reviewed && release.stagingApprovedAt && <button className="button primary" type="button" onClick={() => setConfirming(true)}>Review staging dispatch</button>}
      </div>
      {preview !== undefined && <pre className="code-output preview">{JSON.stringify(preview, null, 2)}</pre>}
    </form>
    {dispatches.length > 0 && <div>
      <div className="panel-heading"><h2>Staging dispatch history</h2></div>
      {checking.error && <div className="panel-body"><ErrorBox message={checking.error} /></div>}
      {dispatches.map(item => <div key={item.id} className="list-row">
        <span className="row-label"><strong>{item.workflow} · {item.workflowRef}</strong><small>{date(item.createdAt)} · {item.target}</small><small>{item.detail}</small>
          {item.remoteRun && <small>GitHub run {item.remoteRun.id} · {date(item.remoteRun.updatedAt)}</small>}
        </span>
        {item.remoteRun
          ? <Badge status={item.remoteRun.conclusion === 'success' ? 'ready'
            : item.remoteRun.status === 'completed' ? 'failed' : 'in_progress'}
            label={(item.remoteRun.conclusion ?? item.remoteRun.status).replaceAll('_', ' ')} />
          : <Badge status={item.status === 'accepted' ? 'todo' : item.status === 'rejected' ? 'failed' : 'blocked'} label={item.status} />}
        {item.remoteRunId && <button type="button" className="button secondary small-button" disabled={checking.busy} onClick={() => void checking.run(async () => {
          const updated = await api.refreshStaging(workspaceId, id, item.id);
          setDispatches(previous => previous.map(current => current.id === item.id ? updated : current));
        })}>Refresh workflow status</button>}
      </div>)}
    </div>}
    {confirming && reviewed && <Modal title="Send staging workflow request" submit="Send staging request"
      onClose={() => setConfirming(false)} busy={sending.busy} error={sending.error} onSubmit={() => void sending.run(async () => {
        const response = await api.dispatch(workspaceId, id, reviewed);
        setDispatches(previous => [response, ...previous]); setConfirming(false);
      })}>
      <p>Send <strong>{release.name}</strong> to <strong>{reviewed.workflow}</strong> at <code>{reviewed.workflowRef}</code> for staging target <strong>{reviewed.target}</strong>.</p>
      <p>Confirm that this workflow enforces staging and checks out the pinned commits.</p>
    </Modal>}
  </section>;
}

export function Integrations({ workspaceId }: { workspaceId: string }) {
  const [provider, setProvider] = useState<Provider>('github_actions');
  const [environment, setEnvironment] = useState<Environment>('staging');
  const [secret, setSecret] = useState('');
  const [notice, setNotice] = useState('');
  const [removing, setRemoving] = useState(false);
  const action = useAction();
  return <>
    <Header title="Integrations" description="Manage workspace credentials for remote CI providers." />
    <section className="panel">
      <div className="panel-heading"><h2><KeyRound size={17} />macOS Keychain</h2><span className="tag">Local storage</span></div>
      <form className="panel-body stack" onSubmit={event => {
        event.preventDefault();
        void action.run(async () => {
          setNotice(''); await api.secret(workspaceId, provider, environment, secret);
          setSecret(''); setNotice('Credential saved to macOS Keychain.');
        });
      }}>
        <p className="muted-text">Credentials are scoped to this workspace, provider, and environment. Staging workflow dispatch uses the GitHub Actions staging credential. Vercel and Supabase credentials for workflows are configured in GitHub.</p>
        <div className="form-grid">
          <ProviderSelect value={provider} onChange={value => { setProvider(value); setSecret(''); setNotice(''); }} />
          <EnvironmentSelect value={environment} onChange={value => { setEnvironment(value); setSecret(''); setNotice(''); }} />
        </div>
        <Field label="Credential"><input type="password" autoComplete="new-password" required value={secret} onChange={event => setSecret(event.target.value)} /></Field>
        <ErrorBox message={removing ? undefined : action.error} />
        {notice && <p className="feedback success" role="status">{notice}</p>}
        <div className="actions">
          <button type="submit" className="button primary" disabled={action.busy}>Save credential</button>
          <button type="button" className="button secondary" disabled={action.busy} onClick={() => setRemoving(true)}>Remove saved credential</button>
        </div>
      </form>
    </section>
    {removing && <Modal title="Remove saved credential" submit="Remove credential" onClose={() => setRemoving(false)}
      busy={action.busy} error={action.error} onSubmit={() => void action.run(async () => {
        await api.secret(workspaceId, provider, environment, null);
        setNotice('Credential removed from macOS Keychain.'); setSecret(''); setRemoving(false);
      })}>
      <p>Remove the saved {providers.find(([id]) => id === provider)?.[1]} credential for {environment} in this workspace.</p>
    </Modal>}
  </>;
}

function ProviderSelect({ value, onChange }: { value: Provider; onChange: (provider: Provider) => void }) {
  return <Field label="Provider"><select value={value} onChange={event => onChange(event.target.value as Provider)}>
    {providers.map(([id, name]) => <option key={id} value={id}>{name}</option>)}
  </select></Field>;
}

function EnvironmentSelect({ value, onChange }: { value: Environment; onChange: (environment: Environment) => void }) {
  return <Field label="Environment"><select value={value} onChange={event => onChange(event.target.value as Environment)}>
    <option value="staging">Staging</option><option value="production">Production</option>
  </select></Field>;
}
