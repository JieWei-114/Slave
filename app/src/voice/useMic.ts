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

  useEffect(() => {
    gone.current = false;
    return () => {
      gone.current = true;
      now.current?.cancel();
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

  const stop = useCallback(async (keep: boolean) => {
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
      if (gone.current) return;
      if (text) tell.current.onText(text);
      else tell.current.onError('Nothing was heard. Is the right microphone chosen in System Settings, Sound?');
    } catch (e) {
      tell.current.onError(String(e));
    }
    setState('off');
  }, []);

  useEffect(() => {
    if (state !== 'on') return;
    const tick = setInterval(() => setSeconds((s) => s + 1), 1000);
    return () => clearInterval(tick);
  }, [state]);
  useEffect(() => {
    if (seconds >= MOST) void stop(true);
  }, [seconds, stop]);

  const time = `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`;
  return { state, time, level, start, stop };
}

export type Mic = ReturnType<typeof useMic>;
