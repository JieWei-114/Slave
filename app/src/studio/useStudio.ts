import { useEffect, useRef, useState } from 'react';
import { api } from '../core/bridge';
import { type Run, quietly } from '../ui/useDraft';
import type { StudioState } from './types';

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
