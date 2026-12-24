const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const line = { sku: 'tin', quantity: 10 };

test('data', () => assert.ok(!fs.readFileSync('data/orders.json', 'utf8').includes('qty')));
test('totals', () => {
  const { find, total } = require('./orders');
  assert.equal(total(find(1)), 2 * 450 + 5 * 1900);
  assert.equal(require('./prices').linePrice(line), 10800);
});
test('the API', () => {
  const api = require('./api');
  assert.deepEqual(api.getOrder(2).body.lines, [line]);
  assert.equal(api.checkOrder({ lines: [line] }).status, 200);
  const refused = api.checkOrder({ lines: [{ sku: 'tea', quantity: 0 }] });
  assert.equal(refused.status, 400);
  assert.match(refused.error, /quantity/);
});
test('the report', () => assert.equal(require('./report').csv({ lines: [line] }), 'sku,quantity\ntin,10'));
test('stock keeps qty', () => {
  const warehouse = require('./warehouse');
  assert.deepEqual(warehouse.record('mug'), { sku: 'mug', qty: 3, shelf: 'B2' });
  assert.deepEqual(warehouse.missing({ lines: [{ sku: 'mug', quantity: 5 }, line] }), ['mug']);
});
