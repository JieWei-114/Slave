import { useEffect, useRef, useState } from 'react';
import { hush, read } from '../voice/aloud';
import { desktop } from '../core/bridge';
import { Level } from '../voice/MicButton';
import { spoken } from '../voice/spoken';
import { useMic } from '../voice/useMic';

/** The small window over other apps: it takes down speech there, and reads what is selected. */
export function Pill() {
  const [note, setNote] = useState('');
  const [reading, setReading] = useState(false);
  const wait = useRef<ReturnType<typeof setTimeout>>(undefined);
  /** Shown a moment, then the window goes. */
  const say = (text: string) => {
    setNote(text);
    void desktop.dictating(false, true);
    clearTimeout(wait.current);
    wait.current = setTimeout(() => {
      setNote('');
      void desktop.dictating(false, false);
    }, 4000);
  };
  const mic = useMic({
    onError: say,
    onSetUp: () => say('Set it up first: Settings, Voice'),
    onText: async (text) => {
      try {
        if (await desktop.writeHere(text)) void desktop.dictating(false, false);
        else say('Copied. Press ⌘V to put it in.');
      } catch (e) {
        say(String(e));
      }
    },
  });

  const now = useRef({ mic, reading });
  now.current = { mic, reading };
  useEffect(() => {
    const begin = () => {
      clearTimeout(wait.current);
      setNote('');
      void desktop.dictating(true, true);
    };
    const offs = [
      desktop.on('dictate', () => {
        const { state, start, stop } = now.current.mic;
        if (state === 'on') void stop(true);
        else if (state === 'off') {
          begin();
          void start();
        }
      }),
      desktop.on<{ text: string; error: string | null }>('read', async ({ text, error }) => {
        // the same keys stop it
        if (now.current.reading) return void hush();
        if (error) return say(error);
        begin();
        setReading(true);
        try {
          await read(spoken(text));
          void desktop.dictating(false, false);
        } catch (e) {
          say(String(e));
        }
        setReading(false);
      }),
      desktop.on('drop', () => {
        const { mic, reading } = now.current;
        if (reading) return void hush();
        if (mic.state !== 'on') return;
        void mic.stop(false);
        void desktop.dictating(false, false);
      }),
    ];
    return () => offs.forEach((off) => void off.then((stop) => stop()));
  }, []);

  if (note) return <p>{note}</p>;
  if (reading) return <p>Reading… Esc stops</p>;
  if (mic.state === 'on') {
    return (
      <p className="on">
        <Level level={mic.level} /> {mic.time} <small>Same keys: write · Esc: drop</small>
      </p>
    );
  }
  return <p>{mic.state === 'writing' ? 'Writing…' : 'One moment…'}</p>;
}
