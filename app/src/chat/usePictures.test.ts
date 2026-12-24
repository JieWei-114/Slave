import { expect, test } from 'vitest';
import { fit } from './usePictures';

test('a large picture is made smaller in proportion, a small one is left as it is', () => {
  expect(fit(4000, 3000)).toEqual([2000, 1500]);
  expect(fit(800, 600)).toEqual([800, 600]);
  expect(fit(20000, 3)).toEqual([2000, 1]);
});
