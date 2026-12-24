export const THEMES = { system: 'As the system', dark: 'Dark', light: 'Light' };
export type Theme = keyof typeof THEMES;

export function theme(): Theme {
  const kept = localStorage.getItem('theme');
  return kept === 'dark' || kept === 'light' ? kept : 'system';
}

/** Also called before the first paint, so the window does not flash. */
export function setTheme(next: Theme) {
  localStorage.setItem('theme', next);
  if (next === 'system') delete document.documentElement.dataset.theme;
  else document.documentElement.dataset.theme = next;
}
