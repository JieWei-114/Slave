import { expect, test } from 'vitest';
import { type Upload, standing } from './useFiles';

const file = (change: Partial<Upload>): Upload => ({ key: 'k', name: 'a.pdf', size: 1, sent: 0, state: 'sending', problem: null, file: null, read: 0, ...change });

test('a file says where it stands in words', () => {
  const pdf = { id: 3, name: 'a.pdf', pages: 12, kept: false };
  expect(standing(file({ sent: 0.424 }))).toBe('42%');
  expect(standing(file({ state: 'waiting' }))).toBe('waits for Conduit: open it');
  expect(standing(file({ state: 'reading', read: 4, file: pdf }))).toBe('reading 4 of 12');
  expect(standing(file({ state: 'ready', file: { ...pdf, pages: 1 } }))).toBe('1 page');
  expect(standing(file({ state: 'error', problem: 'the file is damaged' }))).toBe('the file is damaged');
});
