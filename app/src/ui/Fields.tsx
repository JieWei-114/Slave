import { type CSSProperties, type ReactNode, type TextareaHTMLAttributes, useLayoutEffect, useRef, useState } from 'react';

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

/** What is typed, kept as it is while it is not a value yet; on leaving, the box shows what holds. */
function useTyped<V>(value: V, read: (text: string) => V | undefined, write: (value: V) => string) {
  const [text, setText] = useState(() => write(value));
  const [known, setKnown] = useState(value);
  const own = read(text);
  const same = (a: V | undefined, b: V) => JSON.stringify(a) === JSON.stringify(b);
  if (!same(known, value)) {
    setKnown(value);
    // changed from elsewhere: undone, or another took its place
    if (!same(own, value)) setText(write(value));
  }
  return { text, setText, wrong: own === undefined, settle: () => setText(write(value)) };
}

export const numberIn = (text: string) => {
  // as people write thousands
  const plain = text.trim().replace(/,(?=\d{3}(\D|$))/g, '');
  if (!plain) return null;
  return /^[-+]?(\d+\.?\d*|\.\d+)(e[-+]?\d+)?$/i.test(plain) ? Number(plain) : undefined;
};

/** A number, or none when that is allowed. What cannot be read as one changes nothing. */
export function NumberBox({ value, empty, onChange }: {
  value: number | null;
  /** What no number means; absent when there has to be one. */
  empty?: string;
  onChange: (value: number | null) => void;
}) {
  const may = (text: string) => {
    const read = numberIn(text);
    return read === null && empty === undefined ? undefined : read;
  };
  const box = useTyped(value, may, (v) => (v === null ? '' : String(v)));
  const before = useRef(value);
  return (
    <input
      inputMode="decimal"
      value={box.text}
      placeholder={empty}
      aria-invalid={box.wrong}
      onFocus={() => (before.current = value)}
      onBlur={() => {
        // what was read of it on the way is not what was meant
        if (box.wrong && before.current !== value) onChange(before.current);
        box.settle();
      }}
      onChange={(e) => {
        box.setText(e.target.value);
        const next = may(e.target.value);
        if (next !== undefined) onChange(next);
      }}
    />
  );
}

/** Some words, with commas between them. */
export function WordsBox({ value, onChange }: { value: string[]; onChange: (value: string[]) => void }) {
  const read = (text: string) => text.split(/[,，]/).map((w) => w.trim()).filter(Boolean);
  const box = useTyped(value, read, (v) => v.join(', '));
  return (
    <input
      value={box.text}
      onBlur={box.settle}
      onChange={(e) => {
        box.setText(e.target.value);
        onChange(read(e.target.value));
      }}
    />
  );
}

/** A name over its control; `wide` takes the whole width. */
export function Field({ label, wide, children }: { label: string; wide?: boolean; children: ReactNode }) {
  return (
    <label className={wide ? 'field wide' : 'field'}>
      <span title={label}>{label}</span>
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
