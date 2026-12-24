import type { Group, Machine } from './types';

export const size = (bytes: number) =>
  bytes >= 1024 ** 3 ? `${(bytes / 1024 ** 3).toFixed(bytes < 100 * 1024 ** 3 ? 1 : 0)} GB` : `${Math.round(bytes / 1024 ** 2)} MB`;

export const percent = (cpu: number) => (cpu > 0 && cpu < 1 ? '<1%' : `${Math.round(cpu)}%`);

export type By = 'name' | 'cpu' | 'memory';
type Named = Pick<Group, 'name' | 'cpu' | 'memory'>;

/** The largest first; names from A. */
export const sorted = <T extends Named>(rows: T[], by: By, turned: boolean): T[] => {
  const way = turned ? -1 : 1;
  const first = (a: T, b: T) => (by === 'name' ? a.name.localeCompare(b.name) : b[by] - a[by] || a.name.localeCompare(b.name));
  return [...rows].sort((a, b) => way * first(a, b));
};

export const KINDS = { ai: 'AI', app: 'Apps', system: 'macOS' } as const;

/** What each kind takes, and the part of the memory in use it stands for. */
export function shares({ groups, memory }: Machine) {
  const sums = Object.keys(KINDS).map((kind) => ({
    kind: kind as Group['kind'],
    sum: groups.reduce((all, g) => (g.kind === kind ? all + g.memory : all), 0),
  }));
  const all = sums.reduce((n, s) => n + s.sum, 0) || 1;
  return sums.map((s) => ({ ...s, percent: (s.sum / all) * (memory.used / memory.total) * 100 }));
}
