import { useState } from 'react';
import { hush, read } from './aloud';
import { spoken } from './spoken';

export function ReadButton({ text, onError }: { text: string; onError: (error: string) => void }) {
  const [reading, setReading] = useState(false);
  const press = async () => {
    if (reading) return void hush();
    setReading(true);
    try {
      await read(spoken(text));
    } catch (e) {
      onError(String(e));
    }
    setReading(false);
  };
  return (
    <button className={`ghost read${reading ? ' on' : ''}`} title={reading ? 'Stop reading' : 'Read aloud'} aria-label={reading ? 'Stop reading' : 'Read aloud'} onClick={() => void press()}>
      <svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
        {reading ? <rect x="4" y="4" width="8" height="8" rx="1" /> : <path d="M2 6v4h2.5L8 13V3L4.5 6zM10.5 6a3 3 0 0 1 0 4M12.5 4a6 6 0 0 1 0 8" />}
      </svg>
    </button>
  );
}
