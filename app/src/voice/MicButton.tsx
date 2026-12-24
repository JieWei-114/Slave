import { useEffect } from 'react';
import { useMic } from './useMic';

const MicIcon = () => (
  <svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" aria-hidden>
    <rect x="5.5" y="1.5" width="5" height="8" rx="2.5" />
    <path d="M3 7.5a5 5 0 0 0 10 0M8 12.5v2" />
  </svg>
);

/** Shows how loud it hears. */
export const Level = ({ level }: { level: number }) => (
  <i className="level" style={{ transform: `scale(${0.5 + level / 2})` }} aria-hidden />
);

/** Press, speak, press again: the words come to `onText`. Escape drops them. */
export function MicButton(props: Parameters<typeof useMic>[0]) {
  const { state, time, level, start, stop } = useMic(props);
  useEffect(() => {
    if (state !== 'on') return;
    const key = (e: KeyboardEvent) => {
      if (e.key === 'Escape') void stop(false);
    };
    document.addEventListener('keydown', key);
    return () => document.removeEventListener('keydown', key);
  }, [state, stop]);

  if (state === 'on') {
    return (
      <button type="button" className="mic on" title="Write it down (Escape: drop it)" onClick={() => void stop(true)}>
        <Level level={level} />
        {time} Done
      </button>
    );
  }
  return (
    <button
      type="button"
      className="mic"
      disabled={state !== 'off'}
      title="Speak instead of typing. You see the words before they are sent."
      aria-label="Speak"
      onClick={() => void start()}
    >
      {state === 'writing' ? 'Writing…' : <MicIcon />}
    </button>
  );
}
