import { expect, test } from 'vitest';
import { apply, diffLines, drawnFrom, perFile, turnOf, type View, waits, expand, grouped, score, summary, tightest, until, usedNow } from './state';
import type { Chat, Item } from './types';

const view = (items: Item[] = []): View => ({ chat: { id: 'c' } as Chat, items, running: true, access: 'all', members: {} });

test('text grows as it comes, and the finished text takes its place', () => {
  let v = apply(view(), { chat: 'c', type: 'delta', id: 'm', text: 'hel' });
  v = apply(v, { chat: 'c', type: 'delta', id: 'm', text: 'lo' });
  expect(v.items.map((i) => i.text)).toEqual(['hello']);

  v = apply(v, { chat: 'c', type: 'item', item: { id: 'm', kind: 'text', text: 'hello!' } });
  expect(v.items.map((i) => i.text)).toEqual(['hello!']);
});

test("another chat's notices change nothing", () => {
  const v = view();
  expect(apply(v, { chat: 'other', type: 'running', running: false })).toBe(v);
});

test('a removed line that starts with dashes is shown as removed', () => {
  const kinds = diffLines('--- original\n+++ modified\n@@ -1 +1 @@\n--- a comment\n+x\n').map((l) => l.kind);
  expect(kinds).toEqual(['file', 'file', 'hunk', 'del', 'add']);
});

test("a helper's steps go under it, and its question is the user's too", () => {
  const member = { chat: 'm', turn: 2, agent: 'Haiku', task: 't', changes: true, spent: { fresh: 0, cached: 0, written: 0 }, status: 'running' as const };
  let v = apply(view(), { chat: 'c', type: 'item', item: { id: 'm', kind: 'member', text: '', member } });
  const tool = { action: 'edit' as const, target: 'f', status: 'waiting' as const, approval: 'a' };
  v = apply(v, { chat: 'm', type: 'item', item: { id: 'u', kind: 'user', text: 't' } });
  v = apply(v, { chat: 'm', type: 'item', item: { id: 't1', kind: 'tool', text: '', tool } });

  expect(v.items.length).toBe(1);
  expect(turnOf(v.members.m, 2)?.map((i) => i.id)).toEqual(['u', 't1']);
  expect(turnOf(v.members.m, 1)).toBeUndefined();
  expect(waits(v)).toBe(true);
});

test('a command becomes its text, and what is no command stays as written', () => {
  const commands = [{ name: 'review', text: 'Look at it.' }];
  expect(expand('/review', commands)).toBe('Look at it.');
  expect(expand('/Review only a.ts\nand b.ts', commands)).toBe('Look at it.\n\nonly a.ts\nand b.ts');
  for (const other of ['/Users/me/x is broken', '/reviews', 'see /review', '/compact']) {
    expect(expand(other, commands)).toBe(other);
  }
});

test('an attempt that broke off is not counted as a wrong one', () => {
  const attempt = (mark: 'passed' | 'failed' | 'error', ms: number) => ({
    exercise: 'e', agent: 'a', model: null, at: 0, mark, answer: '', detail: '', ms,
    spent: { fresh: ms, cached: 0, written: 0 },
  });
  const all = score([attempt('passed', 10), attempt('failed', 30), attempt('error', 500)]);
  expect(all).toMatchObject({ passed: 1, tried: 2, errors: 1, ms: 20, spent: { fresh: 20 } });
  expect(score([])).toMatchObject({ passed: 0, tried: 0, ms: 0 });
});

test('the tightest limit counts, and one that started again since is empty', () => {
  const now = 1_000_000_000;
  const at = (percent: number, minutes: number) => ({ label: '', used_percent: percent, resets_at: now / 1000 + minutes * 60 });
  const [old, week] = [at(90, -1), at(32, 60 * 39 + 20)];
  expect(usedNow(old, now)).toBe(0);
  expect(tightest([old, week], now)).toBe(week);
  expect(tightest([], now)).toBeUndefined();
  expect([until(week.resets_at, now), until(at(0, 197).resets_at, now), until(old.resets_at, now)]).toEqual(['1d 15h', '3h 17m', '0m']);
});

test('quiet steps become one line; edits, failures and questions stay in sight', () => {
  const step = (id: string, action: string, status = 'done') =>
    ({ id, kind: 'tool', text: '', tool: { action, status, target: id } }) as unknown as Item;
  const items = [step('a', 'read'), step('b', 'read'), step('c', 'run'), step('d', 'edit'), step('e', 'read'), step('f', 'run', 'failed'), step('g', 'run', 'waiting')];
  const rows = grouped(items);
  expect(rows).toEqual([items.slice(0, 3), ...items.slice(3)]);
  expect(summary(rows[0] as Item[])).toBe('Looked 2 times, ran 1 command');
  expect(grouped([])).toEqual([]);
});

test("git's diff is split by file, also when there is nothing to show line by line", () => {
  const diff = [
    'diff --git a/a b.ts b/a b.ts', 'index 1..2 100644', '--- a/a b.ts\t', '+++ b/a b.ts\t', '@@ -1 +1 @@', '-x', '+diff --git not a header',
    'diff --git a/gone b/gone', 'deleted file mode 100644', 'index 1..0', '--- a/gone', '+++ /dev/null', '@@ -1 +0,0 @@', '-x',
    'diff --git a/p.png b/p.png', 'index 1..2 100644', 'Binary files a/p.png and b/p.png differ', '',
  ].join('\n');

  const files = perFile(diff);

  expect(files.map((f) => f.file)).toEqual(['a b.ts', 'gone (deleted)', 'p.png']);
  expect(files[0]!.diff.trim()).toBe('@@ -1 +1 @@\n-x\n+diff --git not a header');
  expect(files[2]!.diff).toBe('Binary files a/p.png and b/p.png differ');
});

test('what a search led to is drawn, and the drawing comes to an end', () => {
  for (const [first, sought, from] of [[4800, 4321, 4301], [4800, 4900, 4800], [4800, 3, 0], [4800, -1, 0], [0, -1, 0]] as const) {
    expect(drawnFrom(first, sought)).toBe(from);
    expect(drawnFrom(from, sought)).toBe(from);
  }
});
