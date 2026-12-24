import { expect, test } from 'vitest';
import { percent, shares, size, sorted } from './size';
import type { Group, Machine } from './types';

const group = (name: string, kind: Group['kind'], memory: number, cpu: number): Group => ({ name, kind, memory, cpu, parts: [] });
const groups = [group('b', 'app', 1, 9), group('a', 'ai', 3, 0), group('c', 'system', 2, 0)];
const names = (rows: Group[]) => rows.map((g) => g.name).join('');

test('the largest comes first, and equals keep one order', () => {
  expect(names(sorted(groups, 'memory', false))).toBe('acb');
  expect(names(sorted(groups, 'memory', true))).toBe('bca');
  expect(names(sorted(groups, 'cpu', false))).toBe('bac');
  expect(names(sorted(groups, 'name', false))).toBe('abc');
});

test('the bar is as long as the memory in use', () => {
  const machine: Machine = { memory: { total: 10, used: 6, swap: 0, swap_total: 0 }, cores: 8, groups };
  const parts = shares(machine);
  expect(parts.map((p) => p.sum)).toEqual([3, 1, 2]);
  expect(parts.reduce((n, p) => n + p.percent, 0)).toBeCloseTo(60);
});

test('sizes and percents are short', () => {
  expect([size(5 * 1024 ** 2), size(2.55 * 1024 ** 3), size(460 * 1024 ** 3)]).toEqual(['5 MB', '2.5 GB', '460 GB']);
  expect([percent(0), percent(0.4), percent(101.4)]).toEqual(['0%', '<1%', '101%']);
});
