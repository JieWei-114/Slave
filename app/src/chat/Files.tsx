import { useRef, useState } from 'react';
import type { ChatFile } from '../core/types';
import { type Upload, standing } from './useFiles';

const ClipIcon = () => (
  <svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
    <path d="m13.5 7.5-5.6 5.6a3.2 3.2 0 0 1-4.5-4.5l6-6a2.1 2.1 0 0 1 3 3l-6 6a1 1 0 0 1-1.5-1.5l5.4-5.4" />
  </svg>
);

/** Pictures and files alike. */
export function AttachButton({ onAdd }: { onAdd: (files: File[]) => void }) {
  const input = useRef<HTMLInputElement>(null);
  return (
    <>
      <input
        ref={input}
        type="file"
        aria-label="Files to add"
        multiple
        hidden
        onChange={(e) => {
          onAdd([...(e.target.files ?? [])]);
          // the same one may be chosen again
          e.target.value = '';
        }}
      />
      <button type="button" className="mic" title="Add pictures or files: PDF, Word, Excel, text. You can also drop them here" aria-label="Add pictures or files" onClick={() => input.current?.click()}>
        <ClipIcon />
      </button>
    </>
  );
}

/** Those of the message being written. */
export function Uploads({ files, onRemove, onSetUp }: { files: Upload[]; onRemove: (key: string) => void; onSetUp?: () => void }) {
  if (!files.length) return null;
  return (
    <ul className="files" aria-label="Files of this message">
      {files.map((f) => (
        <li key={f.key} className={f.state === 'error' ? 'wrong' : ''}>
          <b title={f.name}>{f.name}</b>
          <small role="status">{standing(f)}</small>
          {f.state === 'key' && onSetUp && (
            <button type="button" onClick={onSetUp}>
              Set up
            </button>
          )}
          <button type="button" className="ghost" aria-label={`Remove ${f.name}`} title="Remove" onClick={() => onRemove(f.key)}>
            ×
          </button>
        </li>
      ))}
    </ul>
  );
}

/** Those of a message that was sent. */
export function Files({ files, onKeep }: { files?: ChatFile[]; onKeep: (file: number) => Promise<unknown> }) {
  const [asked, setAsked] = useState<number | null>(null);
  if (!files?.length) return null;
  return (
    <ul className="files" aria-label="Files">
      {files.map((f) => (
        <li key={f.id}>
          <b title={f.name}>{f.name}</b>
          <small>
            F{f.id}, {f.pages} {f.pages === 1 ? 'page' : 'pages'}
          </small>
          {f.kept ? (
            <small>in your knowledge</small>
          ) : (
            <button
              type="button"
              disabled={asked === f.id}
              title="Now only this chat has it, and it goes with the chat. In your knowledge, Conduit finds it for every question"
              onClick={() => {
                setAsked(f.id);
                void onKeep(f.id).finally(() => setAsked(null));
              }}
            >
              Add to knowledge
            </button>
          )}
        </li>
      ))}
    </ul>
  );
}
