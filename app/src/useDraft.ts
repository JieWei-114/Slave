import { useState } from 'react';

/** Something being edited. What was saved comes back tidied, and replaces it. */
export function useDraft<T>(saved: T) {
  const [draft, setDraft] = useState(saved);
  const [known, setKnown] = useState(saved);
  if (known !== saved) {
    setKnown(saved);
    setDraft(saved);
  }
  const changed = JSON.stringify(draft) !== JSON.stringify(saved);
  return { draft, setDraft, changed, undo: () => setDraft(saved) };
}

export type Run = (work: () => Promise<unknown>) => Promise<void>;
