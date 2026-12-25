import { useState } from 'react';
import { perFile } from '../core/state';
import type { Change } from '../core/types';
import { ToolCard } from './ToolCard';

interface Props {
  change: Change;
  onSettle: (take: boolean) => Promise<unknown>;
}

const REVIEW = { waiting: 'Not in your folder yet', taken: 'In your folder', left: 'Left out' };

/** What a helper changed in its own copy, for the user to take or leave. */
export function ChangeCard({ change, onSettle }: Props) {
  const [busy, setBusy] = useState(false);
  const waiting = change.review === 'waiting';
  const settle = async (take: boolean) => {
    setBusy(true);
    await onSettle(take);
    setBusy(false);
  };
  const count = change.files.length;
  return (
    <div className="steps change">
      <p>
        <b>{REVIEW[change.review]}</b> {count} file{count > 1 ? 's' : ''} changed
      </p>
      {perFile(change.diff).map(({ file, diff }) => (
        <ToolCard key={file} tool={{ action: 'edit', target: file, diff, status: 'done' }} onDecide={() => {}} />
      ))}
      {waiting && change.clash && (
        <p className="wrong">
          Nothing was brought in: the same lines were changed since in {change.clash.join(', ')}. Leave it out, and the
          agent of this chat is told to do it again on the files as they are now.
        </p>
      )}
      {waiting && (
        <div className="settle">
          <button className="primary" disabled={busy} onClick={() => void settle(true)}>
            Bring in
          </button>
          <button disabled={busy} onClick={() => void settle(false)}>
            Leave out
          </button>
        </div>
      )}
    </div>
  );
}
