import { expect, test } from 'vitest';
import { keep, left, quietly } from './useDraft';

const whole = (it: unknown) => it;

test('edits of a page that was left are there again, unless what they began from changed', () => {
  keep('page', { a: 2 }, { a: 1 }, true);

  expect(left('page', { a: 1 }, whole)).toEqual({ a: 2 });
  expect(left('page', { a: 3 }, whole)).toEqual({ a: 3 });
  keep('page', { a: 2 }, { a: 2 }, false);
  expect(left('page', { a: 1 }, whole)).toEqual({ a: 1 });
});

test('what a page reads by itself leaves the message for the user alone, unless it fails too', async () => {
  let error = 'Not sent';
  const run = async (work: () => Promise<unknown>) => {
    error = '';
    return work().then(() => true, (e) => ((error = String(e)), false));
  };

  await quietly(run, async () => 1);
  expect(error).toBe('Not sent');
  await quietly(run, () => Promise.reject('gone'));
  expect(error).toBe('gone');
});
