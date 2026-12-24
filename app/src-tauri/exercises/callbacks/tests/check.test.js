const test = require('node:test');
const assert = require('node:assert');
const { greet } = require('./greet');
const { chain } = require('./chain');
const { team } = require('./team');
const { badge } = require('./badge');

test('the old one is gone', () => assert.equal(require('./users').fetchUser, undefined));
test('greet', async () => {
  assert.equal(await greet(1), 'Hello, Aina');
  assert.equal(await greet(9), 'Hello, guest');
});
test('chain', async () => {
  assert.deepEqual(await chain(3), ['Ravi', 'Wei']);
  await assert.rejects(chain(9), /no user 9/);
});
test('team', async () => {
  assert.deepEqual(await team([3, 9, 1]), ['Ravi', 'Aina']);
  assert.deepEqual(await team([]), []);
});
test('badge still calls back', async () => {
  const ask = (id) => new Promise((resolve) => badge(id, (error, text) => resolve([error?.message ?? null, text])));
  assert.deepEqual(await ask(2), [null, '[2] Wei']);
  assert.deepEqual(await ask(9), ['no user 9', undefined]);
});
