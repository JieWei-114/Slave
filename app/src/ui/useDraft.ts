import { useEffect, useState } from 'react';

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
const answers = new WeakSet<object>();
/** Edits of pages that were left before they were saved, with what they began from. */
const kept = new Map<string, { draft: unknown; from: unknown }>();

/** What came back from saving: tidied, it takes the place of what was edited. */
export function saved<T extends object>(answer: T): T {
  answers.add(answer);
  return answer;
}

/** The edits left behind, unless what they began from is another now. */
export function left<T>(name: string, now: T, of: (it: T) => unknown): T {
  const old = kept.get(name);
  return old && same(old.from, of(now)) ? (old.draft as T) : now;
}

export function keep(name: string, draft: unknown, from: unknown, changed: boolean) {
  if (changed) kept.set(name, { draft, from });
  else kept.delete(name);
}

/** Something being edited. Read again without having been saved, it leaves the edits alone; so does
    a look at another page. `of`: the part of it that the user edits. */
export function useDraft<T extends object>(name: string, now: T, of: (it: T) => unknown = (it) => it) {
  const [draft, setDraft] = useState(() => left(name, now, of));
  const [known, setKnown] = useState(now);
  if (known !== now) {
    setKnown(now);
    if (answers.has(now) || same(of(draft), of(known)) || !same(of(known), of(now))) setDraft(now);
  }
  const changed = !same(of(draft), of(now));
  useEffect(() => keep(name, draft, of(now), changed));
  return { draft, setDraft, changed, undo: () => setDraft(now) };
}

/** Does what the user asked for, and shows what goes wrong. False when it did. */
export type Run = (work: () => Promise<unknown>) => Promise<boolean>;

/** Reads something for the page by itself: what went wrong is told, but a message that is there for the
 * user to read stays, as nobody asked for this. */
export function quietly(run: Run, work: () => Promise<unknown>) {
  return work().catch((e: unknown) => run(() => Promise.reject(e)));
}
