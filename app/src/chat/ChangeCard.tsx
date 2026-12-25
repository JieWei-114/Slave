import { useState } from 'react';
import { perFile } from '../core/state';
import type { Change } from '../core/types';
import { ToolCard } from './ToolCard';

interface Props {
  change: Change;
  onSettle: (take: boolean) => Promise<unknown>;
  onUndo?: () => Promise<unknown>;
}

const REVIEW = { waiting: 'Not in your folder yet', taken: 'In your folder', left: 'Left out' };

/** What a helper changed in its own copy, for the user to take or leave. */
export function ChangeCard({ change, onSettle, onUndo }: Props) {
  const [busy, setBusy] = useState(false);
  const waiting = change.review === 'waiting';
  const act = async (what: () => Promise<unknown>) => {
    setBusy(true);
    await what();
    setBusy(false);
  };
  const settle = (take: boolean) => act(() => onSettle(take));
  const count = change.files.length;
  return (
    <div className="steps change">
      <p>
        <b>{change.undone ? 'Taken out of your folder again' : REVIEW[change.review]}</b> {count} file{count > 1 ? 's' : ''} changed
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
      {change.undo && onUndo && (
        <div className="settle">
          <button
            disabled={busy}
            title="Takes these changes out of your folder again. What else was changed since stays."
            onClick={() => void act(onUndo)}
          >
            Undo
          </button>
        </div>
      )}
      {change.undone && <p>The agent of this chat does not know: tell it, if it goes on with these files.</p>}
    </div>
  );
}
