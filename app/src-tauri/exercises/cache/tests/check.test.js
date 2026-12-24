const test = require('node:test');
const assert = require('node:assert');
const { Cache } = require('./cache');

/** A source whose answers are given by hand. */
function source() {
  const calls = [];
  const load = (key) => new Promise((resolve, reject) => calls.push({ key, resolve, reject }));
  return { calls, load };
}
const soon = () => new Promise((resolve) => setImmediate(resolve));

test('many at once load once', async () => {
  const { calls, load } = source();
  const cache = new Cache(load, 1000);
  const all = [cache.get('a'), cache.get('a'), cache.get('b'), cache.get('a')];
  await soon();
  assert.deepEqual(calls.map((c) => c.key), ['a', 'b']);
  calls[0].resolve(1);
  calls[1].resolve(2);
  assert.deepEqual(await Promise.all(all), [1, 1, 2, 1]);
});
test('0, "", false and null are values too', async () => {
  for (const value of [0, '', false, null]) {
    let loads = 0;
    const cache = new Cache(async () => (loads++, value), 1000);
    assert.equal(await cache.get('a'), value);
    assert.equal(await cache.get('a'), value);
    assert.equal(loads, 1, JSON.stringify(value));
  }
});
test('a failure reaches all who wait, and is not kept', async () => {
  const { calls, load } = source();
  const cache = new Cache(load, 1000);
  const both = Promise.allSettled([cache.get('a'), cache.get('a')]);
  await soon();
  calls[0].reject(new Error('down'));
  assert.deepEqual((await both).map((r) => r.status), ['rejected', 'rejected']);
  const again = cache.get('a');
  await soon();
  assert.equal(calls.length, 2);
  calls[1].resolve(5);
  assert.equal(await again, 5);
});
test('what was loading when it was dropped is not kept', async () => {
  const { calls, load } = source();
  const cache = new Cache(load, 1000);
  const before = cache.get('a');
  await soon();
  cache.drop('a');
  const after = cache.get('a');
  await soon();
  assert.equal(calls.length, 2, 'asked after the drop: loads again');
  calls[1].resolve('new');
  assert.equal(await after, 'new');
  calls[0].resolve('old');
  await before;
  assert.equal(await cache.get('a'), 'new');
});
test('it grows old', async () => {
  let time = 0;
  let loads = 0;
  const cache = new Cache(async () => ++loads, 100, () => time);
  await cache.get('a');
  time = 99;
  assert.equal(await cache.get('a'), 1);
  time = 200;
  assert.equal(await cache.get('a'), 2);
});
