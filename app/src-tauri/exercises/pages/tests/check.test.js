const test = require('node:test');
const assert = require('node:assert');
const { page } = require('./orders');

const walk = (orders, size, between = (o) => o) => {
  const seen = [];
  let cursor;
  for (let n = 0; n < 50; n++) {
    const { items, next } = page(orders, { size, cursor });
    assert.ok(items.length <= size);
    if (cursor) assert.ok(items.length > 0, 'an empty last page');
    seen.push(...items.map((o) => o.id));
    if (next === null) return seen;
    assert.equal(typeof next, 'string');
    cursor = next;
    orders = between(orders);
  }
  assert.fail('it never ends');
};
const at = (...times) => times.map((t, n) => ({ id: `o${n}`, at: t }));

test('orders of the same moment', () => {
  const orders = at(5, 5, 5, 5, 3, 3, 0, 0, 0);
  for (const size of [1, 2, 3, 4, 9, 20]) {
    const seen = walk(orders, size);
    assert.equal(seen.length, 9, `size ${size}`);
    assert.equal(new Set(seen).size, 9);
  }
});
test('newest first', () => assert.deepEqual(walk(at(1, 9, 4), 2), ['o1', 'o2', 'o0']));
test('a store that gives them in another order each time', () => {
  const seen = walk(at(5, 5, 5, 5, 5, 5, 5), 2, (o) => [...o].reverse());
  assert.equal(new Set(seen).size, 7);
});
test('a new order in between moves nothing', () => {
  let n = 0;
  const seen = walk(at(5, 5, 5, 5), 2, (o) => [{ id: `new${n++}`, at: 9 }, ...o]);
  assert.deepEqual([...seen].sort(), ['o0', 'o1', 'o2', 'o3']);
});
test('nothing there', () => assert.deepEqual(page([], { size: 3 }), { items: [], next: null }));
