import { useCallback, useEffect, useRef, useState } from 'react';
import { hush } from './aloud';
import { api } from '../core/bridge';
import { type Recording, record } from './mic';

/** The most the backend takes at a time. */
const MOST = 290;

interface Told {
  onText: (text: string) => void;
  onError: (error: string) => void;
  onSetUp: () => void;
}

/** Records, and has it written down. */
export function useMic(told: Told) {
  const [state, setState] = useState<'off' | 'starting' | 'on' | 'writing'>('off');
  const [seconds, setSeconds] = useState(0);
  const [level, setLevel] = useState(0);
  const now = useRef<Recording | null>(null);
  const gone = useRef(false);
  const tell = useRef(told);
  tell.current = told;
  const stop = useRef(async (_: boolean) => {});

  useEffect(() => {
    gone.current = false;
    return () => {
      gone.current = true;
      // what was said until now still goes where it was meant to
      void stop.current(true);
    };
  }, []);

  const start = useCallback(async () => {
    setState('starting');
    // it would hear itself
    void hush();
    try {
      if (!(await api.voice()).ready) {
        setState('off');
        return tell.current.onSetUp();
      }
      const recording = await record(setLevel);
      if (gone.current) return recording.cancel();
      now.current = recording;
      setSeconds(0);
      setState('on');
      // gets ready while the user speaks; what goes wrong is told when it is needed
      api.hear().catch(() => {});
    } catch (e) {
      setState('off');
      tell.current.onError(String(e));
    }
  }, []);

  const end = useCallback(async (keep: boolean) => {
    const recording = now.current;
    now.current = null;
    if (!recording) return;
    if (!keep) {
      recording.cancel();
      return setState('off');
    }
    setState('writing');
    try {
      const sound = await recording.finish();
      const text = sound && (await api.hear(sound));
      if (text) tell.current.onText(text);
      else tell.current.onError('Nothing was heard. Is the right microphone chosen in System Settings, Sound?');
    } catch (e) {
      tell.current.onError(String(e));
    }
    setState('off');
  }, []);

  stop.current = end;

  useEffect(() => {
    if (state !== 'on') return;
    const tick = setInterval(() => setSeconds((s) => s + 1), 1000);
    return () => clearInterval(tick);
  }, [state]);
  useEffect(() => {
    if (seconds >= MOST) void end(true);
  }, [seconds, end]);

  const time = `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`;
  return { state, time, level, start, stop: end };
}

