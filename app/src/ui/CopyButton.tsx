import { useState } from 'react';

/** Copies what `text` gives, and says so for a moment. */
export function CopyButton({ what, className = '', text }: { what: string; className?: string; text: () => string }) {
  const [said, setSaid] = useState('');
  const press = async () => {
    try {
      await navigator.clipboard.writeText(text());
      setSaid('Copied');
    } catch {
      setSaid('Could not copy');
    }
    setTimeout(() => setSaid(''), 1500);
  };
  return (
    <button type="button" className={`ghost copy ${className}`} title={what} aria-label={said || what} onClick={() => void press()}>
      {said || (
        <svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinejoin="round" aria-hidden>
          <path d="M5.5 5.5h8v8h-8zM10.5 5.5v-3h-8v8h3" />
        </svg>
      )}
    </button>
  );
}
