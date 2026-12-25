import { expect, test } from 'vitest';
import { keep, left } from './useDraft';

const whole = (it: unknown) => it;

test('edits of a page that was left are there again, unless what they began from changed', () => {
  keep('page', { a: 2 }, { a: 1 }, true);

  expect(left('page', { a: 1 }, whole)).toEqual({ a: 2 });
  expect(left('page', { a: 3 }, whole)).toEqual({ a: 3 });
  keep('page', { a: 2 }, { a: 2 }, false);
  expect(left('page', { a: 1 }, whole)).toEqual({ a: 1 });
});
