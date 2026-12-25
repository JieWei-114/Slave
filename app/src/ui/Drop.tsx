import { useState } from 'react';

/** Asks once more before it removes. */
export function Drop({ what, about, disabled, label = 'Remove', onDrop }: { what: string; about?: string; disabled?: boolean; label?: string; onDrop: () => void }) {
  const [sure, setSure] = useState(false);
  return (
    <button
      type="button"
      disabled={disabled}
      title={about}
      onBlur={() => setSure(false)}
      onClick={() => {
        setSure(!sure);
        if (sure) onDrop();
      }}
    >
      {sure ? `Remove ${what} for good?` : label}
    </button>
  );
}
