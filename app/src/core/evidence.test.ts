import { expect, it } from 'vitest';
import { evidence } from './evidence';

it('takes the evidence off the end of an answer, and nothing else', () => {
  const text = 'Gold rose [1].\n\n[1] is a number here.\n\n**Evidence**\n[1] "Gold rose 2%" https://www.a.test/x\n- [2] “央行买进” — 新华社 (https://b.test/y)';
  const { said, sources } = evidence(text);
  expect(said.trimEnd()).toBe('Gold rose [1].\n\n[1] is a number here.');
  expect(sources.map((s) => [s.n, s.quote, s.site])).toEqual([
    ['1', 'Gold rose 2%', 'a.test'],
    ['2', '央行买进', 'b.test'],
  ]);
  expect(evidence('See "this" https://a.test').sources).toEqual([]);
});

it('does not hang the window on a long line that is nearly evidence', () => {
  const start = performance.now();
  evidence(`[1] "${'」http://a…'.repeat(1000)} x`);
  expect(performance.now() - start).toBeLessThan(200);
});
