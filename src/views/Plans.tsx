import { ArrowLeft, ChevronRight, ClipboardList, ListTodo, Pencil, Plus } from 'lucide-react';
import { useState } from 'react';
import { api, type Entry, type Plan, type Status, type Task } from '../api';
import { Badge, Empty, Field, Header, Markdown, Modal, useAction } from '../ui';

const statuses: [Status, string][] = [['todo', 'To do'], ['in_progress', 'In progress'], ['done', 'Done']];

export function Plans({ workspaceId, plans, tasks, refresh }: { workspaceId: string; plans: Plan[]; tasks: Task[]; refresh: () => Promise<void> }) {
  const [active, setActive] = useState<string>();
  const [editor, setEditor] = useState<{ kind: 'plan' | 'task'; entry?: Entry }>();
  const plan = plans.find(item => item.id === active);
  const ownTasks = tasks.filter(task => task.planId === active);
  return <>
    {plan
      ? <>
        <button type="button" className="text-button back" onClick={() => setActive(undefined)}><ArrowLeft size={16} />Plans</button>
        <Header title={plan.title} description={`${ownTasks.filter(task => task.status === 'done').length} of ${ownTasks.length} tasks complete`}
          actions={<><button type="button" className="button secondary" onClick={() => setEditor({ kind: 'plan', entry: plan })}><Pencil size={15} />Edit plan</button>
            <button type="button" className="button primary" onClick={() => setEditor({ kind: 'task' })}><Plus size={16} />New task</button></>} />
        <section className="panel">
          <div className="panel-heading"><h2><ClipboardList size={17} />Description</h2><Badge status={plan.status} /></div>
          <div className="panel-body"><Markdown source={plan.markdown} /></div>
        </section>
        <div className="kanban spaced">
          {statuses.map(([status, title]) => <section key={status} className="panel">
            <div className="panel-heading"><h2>{title}</h2><span className="tag">{ownTasks.filter(task => task.status === status).length}</span></div>
            {ownTasks.filter(task => task.status === status).map(task => <button type="button" key={task.id} className="list-row row-button" onClick={() => setEditor({ kind: 'task', entry: task })}>
              <span className="row-label"><strong>{task.title}</strong></span><Pencil size={14} />
            </button>)}
            {!ownTasks.some(task => task.status === status) && <p className="row-note">No tasks</p>}
          </section>)}
        </div>
      </>
      : <>
        <Header title="Plans" description="Write plans in Markdown and track tasks as work progresses."
          actions={<button type="button" className="button primary" onClick={() => setEditor({ kind: 'plan' })}><Plus size={17} />New plan</button>} />
        <section className="panel">
          {plans.length === 0
            ? <Empty icon={ListTodo} title="No plans yet" description="Create a plan to capture requirements, acceptance criteria, and tasks."
              action={<button type="button" className="button secondary" onClick={() => setEditor({ kind: 'plan' })}><Plus size={16} />Create plan</button>} />
            : <><div className="panel-heading"><h2><ListTodo size={17} />Workspace plans</h2></div>{plans.map(item => {
              const own = tasks.filter(task => task.planId === item.id);
              return <button type="button" key={item.id} className="list-row row-button" onClick={() => setActive(item.id)}>
                <span className="tile small amber"><ClipboardList size={17} /></span>
                <span className="row-label"><strong>{item.title}</strong><small>{own.filter(task => task.status === 'done').length} of {own.length} tasks complete</small></span>
                <Badge status={item.status} /><ChevronRight size={16} />
              </button>;
            })}</>}
        </section>
      </>}
    {editor && <EntryForm key={editor.entry?.id ?? editor.kind} title={`${editor.entry ? 'Edit' : 'New'} ${editor.kind}`} entry={editor.entry}
      close={() => setEditor(undefined)} save={async value => {
        if (editor.kind === 'task' && plan) await api.task(workspaceId, plan.id, value);
        if (editor.kind === 'plan') setActive(await api.plan(workspaceId, value));
        await refresh(); setEditor(undefined);
      }} />}
  </>;
}

function EntryForm({ title, entry, close, save }: {
  title: string; entry?: Entry; close: () => void; save: (value: Omit<Entry, 'id'> & { id: string | null }) => Promise<void>;
}) {
  const [name, setName] = useState(entry?.title ?? '');
  const [markdown, setMarkdown] = useState(entry?.markdown ?? '');
  const [status, setStatus] = useState<Status>(entry?.status ?? 'todo');
  const [preview, setPreview] = useState(false);
  const action = useAction();
  return <Modal title={title} submit="Save" busy={action.busy} error={action.error} onClose={close}
    onSubmit={() => void action.run(() => save({ id: entry?.id ?? null, title: name, markdown, status }))}>
    <Field label="Title"><input required value={name} onChange={event => setName(event.target.value)} maxLength={150} /></Field>
    <Field label="Status"><select value={status} onChange={event => setStatus(event.target.value as Status)}>
      {statuses.map(([value, name]) => <option key={value} value={value}>{name}</option>)}
    </select></Field>
    {preview
      ? <div className="inset"><Markdown source={markdown} /></div>
      : <Field label="Description (Markdown)"><textarea value={markdown} onChange={event => setMarkdown(event.target.value)} rows={8} /></Field>}
    <button type="button" className="text-button" onClick={() => setPreview(!preview)}>{preview ? 'Edit Markdown' : 'Preview Markdown'}</button>
  </Modal>;
}
