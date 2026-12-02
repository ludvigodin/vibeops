import { AlertCircle, ArrowRight, LoaderCircle, X, type LucideIcon } from 'lucide-react';
import { cloneElement, useCallback, useEffect, useId, useRef, useState, type FormEvent, type ReactElement, type ReactNode } from 'react';
import { micromark } from 'micromark';
import DOMPurify from 'dompurify';

export function useAction() {
  const running = useRef(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  async function run(action: () => Promise<unknown>) {
    if (running.current) return;
    running.current = true;
    setError('');
    setBusy(true);
    try { await action(); }
    catch (cause) { setError(String(cause)); }
    finally { running.current = false; setBusy(false); }
  }
  return { busy, error, run };
}

export function ErrorBox({ message }: { message?: string }) {
  return message ? <div className="feedback error" role="alert"><AlertCircle size={16} /><span>{message}</span></div> : null;
}

export function Header({ title, description, actions }: { title: string; description: ReactNode; actions?: ReactNode }) {
  return <header className="page-header">
    <div className="page-heading"><h1>{title}</h1><p>{description}</p></div>
    {actions && <div className="actions">{actions}</div>}
  </header>;
}

export function Empty({ icon: Icon, title, description, action }: { icon: LucideIcon; title: string; description?: string; action?: ReactNode }) {
  return <div className="empty">
    <span className="tile violet"><Icon size={20} /></span>
    <h3>{title}</h3>
    {description && <p>{description}</p>}
    {action}
  </div>;
}

export function Field({ label, hint, action, children }: {
  label: string; hint?: string; action?: ReactNode;
  children: ReactElement<{ id?: string; 'aria-describedby'?: string }>;
}) {
  const generatedId = useId();
  const id = children.props.id ?? generatedId;
  const hintId = hint ? `${id}-hint` : undefined;
  const describedBy = [children.props['aria-describedby'], hintId].filter(Boolean).join(' ');
  const control = cloneElement(children, { id, 'aria-describedby': describedBy || undefined });
  return <div className="field">
    <label htmlFor={id}>{label}</label>
    {action ? <div className="input-group">{control}{action}</div> : control}
    {hint && <small id={hintId}>{hint}</small>}
  </div>;
}

export function Modal({ title, children, onClose, onSubmit, submit, busy, error, disabled }: {
  title: string; children: ReactNode; onClose: () => void; onSubmit: () => void;
  submit: string; busy: boolean; error?: string; disabled?: boolean;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const element = dialog.current;
    element?.showModal();
    element?.querySelector<HTMLElement>('.modal-body :is(input:not([type="checkbox"]), textarea, select):not([disabled])')?.focus();
  }, []);
  const submitForm = (event: FormEvent) => { event.preventDefault(); if (!busy && !disabled) onSubmit(); };
  return <dialog ref={dialog} onCancel={event => { event.preventDefault(); if (!busy) onClose(); }} aria-label={title}>
    <form onSubmit={submitForm}>
      <div className="modal-header">
        <h2>{title}</h2>
        <button className="icon-button" type="button" aria-label="Close dialog" disabled={busy} onClick={onClose}><X size={19} /></button>
      </div>
      <div className="modal-body">{children}<ErrorBox message={error} /></div>
      <div className="modal-footer">
        <button type="button" className="button secondary" onClick={onClose} disabled={busy}>Cancel</button>
        <button type="submit" className="button primary" disabled={busy || disabled}>
          {busy && <LoaderCircle size={16} className="spin" />}{submit}
        </button>
      </div>
    </form>
  </dialog>;
}

const labels: Record<string, string> = {
  todo: 'To do', in_progress: 'In progress', done: 'Done', running: 'Running', succeeded: 'Passed',
  failed: 'Failed', cancelled: 'Cancelled', interrupted: 'Interrupted',
};

export function Badge({ status, label }: { status: string; label?: string }) {
  const tone = ['done', 'succeeded', 'ready'].includes(status) ? 'green'
    : ['running', 'in_progress'].includes(status) ? 'violet'
    : status === 'failed' ? 'red' : status === 'blocked' ? 'amber' : 'muted';
  return <span className={`badge ${tone}`}><i />{label ?? labels[status] ?? status}</span>;
}

export function Markdown({ source }: { source: string }) {
  const renderMarkdown = useCallback((element: HTMLDivElement | null) => {
    if (!element) return;
    const content = DOMPurify.sanitize(micromark(source), { RETURN_DOM_FRAGMENT: true, FORBID_TAGS: ['a', 'img'] });
    element.replaceChildren(content);
  }, [source]);
  if (!source.trim()) return <p className="muted-text">No description yet.</p>;
  return <div className="markdown" ref={renderMarkdown} />;
}

export function ArrowLink({ children, onClick }: { children: ReactNode; onClick: () => void }) {
  return <button type="button" className="text-button" onClick={onClick}>{children}<ArrowRight size={14} /></button>;
}

const dates = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });
export function date(value: string) { return dates.format(new Date(value)); }
export function short(commit: string) { return commit.slice(0, 9); }
