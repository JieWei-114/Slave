import { type ReactNode, useEffect, useRef } from 'react';

/** A button that shows more; a click elsewhere or Escape closes it again. */
export function Popover({ label, title, className = '', children }: {
  label: ReactNode;
  title: string;
  className?: string;
  children: ReactNode;
}) {
  const box = useRef<HTMLDetailsElement>(null);
  useEffect(() => {
    const close = (e: Event) => {
      const open = box.current;
      if (!open?.open) return;
      if (e instanceof KeyboardEvent ? e.key === 'Escape' : !open.contains(e.target as Node)) open.open = false;
    };
    document.addEventListener('pointerdown', close);
    document.addEventListener('keydown', close);
    return () => {
      document.removeEventListener('pointerdown', close);
      document.removeEventListener('keydown', close);
    };
  }, []);
  return (
    <details ref={box} className={`pop ${className}`}>
      <summary title={title}>{label}</summary>
      <div>{children}</div>
    </details>
  );
}
