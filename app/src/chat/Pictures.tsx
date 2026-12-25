import { useEffect, useRef, useState } from 'react';

/** Those of the message being written. */
export function Chosen({ pictures, onRemove }: { pictures: string[]; onRemove: (at: number) => void }) {
  if (!pictures.length) return null;
  return (
    <div className="pictures">
      {pictures.map((url, at) => (
        <span key={at}>
          <img src={url} alt={`Picture ${at + 1}`} />
          <button type="button" aria-label={`Remove picture ${at + 1}`} title="Remove" onClick={() => onRemove(at)}>
            ×
          </button>
        </span>
      ))}
    </div>
  );
}

/** The last few looked at; each may take megabytes. */
const known = new Map<string, Promise<string>>();
const KEPT = 12;

function Picture({ name, load }: { name: string; load: (name: string) => Promise<string> }) {
  const [url, setUrl] = useState('');
  const [large, setLarge] = useState(false);
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    let gone = false;
    const loading = known.get(name) ?? load(name);
    known.delete(name);
    known.set(name, loading);
    if (known.size > KEPT) known.delete(known.keys().next().value!);
    loading.then(
      (found) => !gone && setUrl(found),
      () => known.delete(name),
    );
    return () => {
      gone = true;
    };
  }, [name]);
  useEffect(() => {
    if (large) dialog.current?.showModal();
  }, [large]);
  if (!url) return <span className="missing">Picture</span>;
  return (
    <span>
      <button type="button" aria-label="Show the picture larger" onClick={() => setLarge(true)}>
        <img src={url} alt="" />
      </button>
      {large && (
        <dialog ref={dialog} className="large" onClose={() => setLarge(false)} onClick={() => dialog.current?.close()}>
          <img src={url} alt="" />
        </dialog>
      )}
    </span>
  );
}

/** Those of a message that was sent. */
export function Pictures({ names, load }: { names?: string[]; load: (name: string) => Promise<string> }) {
  if (!names?.length) return null;
  return (
    <div className="pictures">
      {names.map((name) => (
        <Picture key={name} name={name} load={load} />
      ))}
    </div>
  );
}
