import { expect, test } from 'vitest';
import { type View, apply, withMember } from './state';
import type { Chat, Notice } from './types';

const said = (chat: string, n: number, text: string): Notice => ({ chat, n, type: 'delta', id: 'a', text });

test('a chat opened while its answer is written has each piece once, whichever way it came', () => {
  // the runtime looked after the second piece; the third came before its answer was here
  const read: View = { chat: { id: 'c' } as Chat, access: 'all', running: true, members: {}, n: 2, items: [{ id: 'a', kind: 'text', text: 'one two ' }] };
  const since = [said('c', 2, 'two '), said('c', 3, 'three')];

  expect(since.reduce(apply, read).items[0]!.text).toBe('one two three');
});

test("a helper's steps read just now have what came meanwhile, and nothing of another chat", () => {
  const view: View = { chat: { id: 'c' } as Chat, access: 'all', running: true, members: {}, items: [] };
  const steps = { items: [{ id: 'a', kind: 'text' as const, text: 'x' }], running: true, n: 5 };

  const next = withMember(view, 'm', steps, [said('m', 5, 'x'), said('m', 6, 'y'), said('c', 7, 'no')]);

  expect(next.members.m!.items[0]!.text).toBe('xy');
  expect(next.items).toEqual([]);
});
