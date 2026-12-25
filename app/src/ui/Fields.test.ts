import { expect, test } from 'vitest';
import { numberIn } from './Fields';

test('numbers are read as people write them, and what is half written is none', () => {
  expect(['1e-4', '1,000', '-.5', '2E3', ''].map(numberIn)).toEqual([0.0001, 1000, -0.5, 2000, null]);
  expect(['1e-', '1,0', 'x', '1 2'].map(numberIn)).toEqual([undefined, undefined, undefined, undefined]);
});
