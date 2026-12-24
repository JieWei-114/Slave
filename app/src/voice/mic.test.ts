import { expect, test } from 'vitest';
import { toBase64 } from './mic';

test('sound becomes PCM16, too loud is cut off and a long one is whole', () => {
  const bytes = Uint8Array.from(atob(toBase64(new Float32Array([0, 1, -2]))), (c) => c.charCodeAt(0));
  const pcm = new DataView(bytes.buffer);

  expect([0, 2, 4].map((at) => pcm.getInt16(at, true))).toEqual([0, 32767, -32767]);
  expect(atob(toBase64(new Float32Array(100_000))).length).toBe(200_000);
});
