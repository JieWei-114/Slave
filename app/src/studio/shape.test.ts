import { expect, test } from 'vitest';
import { grown, layersOf, learning, newLayers, planned, rule, shrunk } from './shape';
import type { About } from './types';

const layer = { norm: 2304, up_proj: 3145728, down_proj: 3145728, gate_proj: 3145728, o_proj: 2097152, v_proj: 1048576, k_proj: 1048576, q_proj: 2097152 };
/** Qwen3-0.6B, as the studio reads it. */
const about: About = {
  type: 'qwen3', grows: true, quantized: null, bytes: 0, numbers: 596049920, licence: null, extra: [], new: [7],
  parts: { embed: 155582464 },
  layers: Array.from({ length: 28 }, () => layer),
  shape: { layers: 28, hidden: 1024, ffn: 3072, heads: 16, kv_heads: 8, head_dim: 128, vocab: 151936, tied: true },
};

test('layers are named as the trainer reads them', () => {
  expect(layersOf('0-2, 27', 28, [])).toEqual([0, 1, 2, 27]);
  expect(layersOf('last 2, new', 28, [7])).toEqual([7, 26, 27]);
  expect(layersOf('28', 28, [])).toBe('Layers go from 0 to 27');
  expect(layersOf('some', 28, [])).toMatch(/^Write/);
});

test('the last rule that names a part decides', () => {
  const plan = planned(about, [rule('last 8', ['q_proj', 'v_proj'], 'lora'), rule('25', ['q_proj'], 'freeze')]);

  expect(plan.get('25:q_proj')!.do).toBe('freeze');
  expect(plan.get('25:v_proj')!.do).toBe('lora');
  // the trainer counted these too: 8 layers of q and v at rank 8, less one q
  expect(learning(about, plan)).toBe(8 * 8 * (1024 + 2048 + 1024 + 1024) - 8 * (1024 + 2048));
});

test('new layers get the numbers the trainer gives them, and the size is right', () => {
  const plan = { layers: [{ at: 14, count: 1, like: 'before' as const }, { at: 7, count: 1, like: 'before' as const }, { at: 28, count: 2, like: 'before' as const }], begin: 'random' as const, seed: 0, parts: [] };

  expect(newLayers(plan)).toEqual([7, 15, 30, 31]);
  // norms inside attention are left out of the estimate
  expect(Math.abs(grown(about, plan).numbers / 658973696 - 1)).toBeLessThan(0.001);
});

test('a smaller model has as many numbers as the studio counts, and what cannot go is said', () => {
  // the studio made this one of Qwen3-0.6B
  const after = shrunk(about, { drop: '4, 9', ffn: 2048, kv_heads: 6 });

  expect(after.layers).toBe(26);
  expect(Math.abs(after.numbers / 441904640 - 1)).toBeLessThan(0.001);
  expect(shrunk(about, { drop: '28' }).wrong).toMatch(/0 to 27/);
  expect(shrunk(about, { drop: '', ffn: 3072 }).wrong).toMatch(/can stay/);
});
