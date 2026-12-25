import { useEffect, useRef, useState } from 'react';
import { api } from '../core/bridge';
import type { Run } from '../ui/useDraft';
import type { StudioState } from './types';

/** Reads something for the page by itself: what went wrong is told, but a message that is there for the
 * user to read stays, as nobody asked for this. */
export function quietly(run: Run, work: () => Promise<unknown>) {
  return work().catch((e: unknown) => run(() => Promise.reject(e)));
}

/** What there is, read again as the studio moves on: one look at a time, and the last is never missed. */
export function useStudio(beat: number, run: Run): StudioState | null {
  const [state, setState] = useState<StudioState | null>(null);
  const looking = useRef(false);
  const again = useRef(false);
  useEffect(() => {
    if (looking.current) {
      again.current = true;
      return;
    }
    looking.current = true;
    void quietly(run, async () => {
      do {
        again.current = false;
        setState(await api.studio());
      } while (again.current);
    }).finally(() => (looking.current = false));
  }, [beat, run]);
  return state;
}
