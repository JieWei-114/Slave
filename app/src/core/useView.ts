import { useCallback, useRef, useState } from 'react';
import { type View, apply } from './state';
import type { Notice } from './types';

/** The open chat. Text comes in hundreds of pieces a second: it is drawn once for all that came in
    a moment. */
export function useView() {
  const [view, setView] = useState<View | null>(null);
  const queue = useRef<Notice[]>([]);
  const flush = useCallback(() => {
    const notices = queue.current;
    if (!notices.length) return;
    queue.current = [];
    setView((v) => v && notices.reduce(apply, v));
  }, []);
  const hear = useCallback(
    (notice: Notice) => {
      if (queue.current.push(notice) === 1) setTimeout(flush, notice.type === 'delta' ? 33 : 0);
    },
    [flush],
  );
  const change = useCallback((next: View | null | ((old: View | null) => View | null)) => {
    // what came before belongs to the old view, or is in the new one
    flush();
    setView(next);
  }, [flush]);
  return { view, setView: change, hear };
}
