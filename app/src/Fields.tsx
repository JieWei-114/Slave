import { type CSSProperties, type ReactNode, type TextareaHTMLAttributes, useLayoutEffect, useRef } from 'react';

/** As tall as what is written, up to the limit in the style sheet. */
export function useGrow(value: string) {
  const box = useRef<HTMLTextAreaElement>(null);
  useLayoutEffect(() => {
    const grow = () => {
      const area = box.current;
      if (!area) return;
      area.style.height = 'auto';
      area.style.height = `${area.scrollHeight + area.offsetHeight - area.clientHeight}px`;
    };
    grow();
    window.addEventListener('resize', grow);
    return () => window.removeEventListener('resize', grow);
  }, [value]);
  return box;
}

type TextProps = Omit<TextareaHTMLAttributes<HTMLTextAreaElement>, 'onChange'> & {
  value: string;
  onChange: (value: string) => void;
};

/** Text of one line or many. */
export function Text({ value, onChange, ...rest }: TextProps) {
  return <textarea rows={1} {...rest} ref={useGrow(value)} value={value} onChange={(e) => onChange(e.target.value)} />;
}

/** A name over its control; `wide` takes the whole width. */
export function Field({ label, wide, children }: { label: string; wide?: boolean; children: ReactNode }) {
  return (
    <label className={wide ? 'field wide' : 'field'}>
      <span>{label}</span>
      {children}
    </label>
  );
}

/** Lines that share their columns, named once at the top. */
export function Table({ columns, names, children }: { columns: string; names: string[]; children: ReactNode }) {
  return (
    <div className={names.length > 2 ? 'card table many' : 'card table'} style={{ '--columns': `${columns} var(--h-ctl)` } as CSSProperties}>
      <div className="names">
        {names.map((name) => (
          <span key={name}>{name}</span>
        ))}
      </div>
      {children}
    </div>
  );
}

export function Remove({ what, onClick }: { what: string; onClick: () => void }) {
  return (
    <button className="ghost remove" aria-label={`Remove ${what}`} title="Remove" onClick={onClick}>
      ×
    </button>
  );
}

/** One line that says what it is, and opens to be changed. */
export function Fold({ name, about, before, open, onToggle, children }: {
  name: string;
  about: ReactNode;
  before?: ReactNode;
  open: boolean;
  onToggle: () => void;
  children: ReactNode;
}) {
  return (
    <div className="fold">
      <div>
        {before}
        <button aria-expanded={open} onClick={onToggle}>
          <b>{name}</b>
          <small>{about}</small>
          <i aria-hidden />
        </button>
      </div>
      {open && <div className="form">{children}</div>}
    </div>
  );
}

/** Something to set: what it is on the left, the control on the right. */
export function Setting({ name, about, children }: { name: string; about?: string; children: ReactNode }) {
  return (
    <label className="setting">
      <span>
        <b>{name}</b>
        {about && <small>{about}</small>}
      </span>
      {children}
    </label>
  );
}

/** There only while something is not saved. */
export function SaveBar({ changed, onUndo, onSave }: { changed: boolean; onUndo: () => void; onSave: () => void }) {
  if (!changed) return null;
  return (
    <div className="savebar" role="status">
      <span>Not saved yet</span>
      <button onClick={onUndo}>Undo</button>
      <button className="primary" onClick={onSave}>
        Save
      </button>
    </div>
  );
}
