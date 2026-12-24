const test = require('node:test');
const assert = require('node:assert');
const { Store } = require('./store');
const { Wallet } = require('./wallet');

const open = (accounts) => {
  const store = new Store(Object.fromEntries(Object.entries(accounts).map(([name, cents]) => [`account:${name}`, cents])));
  return { store, wallet: new Wallet(store) };
};
const all = async (wallet, ...names) => Promise.all(names.map((name) => wallet.balance(name)));
/** One that waits for itself must fail, not hang. */
const intime = (work) => {
  let timer;
  const late = new Promise((_, fail) => (timer = setTimeout(() => fail(new Error('it hangs')), 2000)));
  return Promise.race([work, late]).finally(() => clearTimeout(timer));
};

test('the same transfer sent many times at once is done once', async () => {
  const { wallet } = open({ a: 100 });
  const order = { id: '1', from: 'a', to: 'b', cents: 30 };
  const answers = await intime(Promise.all([1, 2, 3].map(() => wallet.transfer({ ...order }))));
  answers.forEach((answer) => assert.deepEqual(answer, order));
  assert.deepEqual(await all(wallet, 'a', 'b'), [70, 30]);
});
test('sent again when the money is gone, it still says done', async () => {
  const { wallet } = open({ a: 100 });
  const order = { id: '1', from: 'a', to: 'b', cents: 100 };
  await intime(wallet.transfer(order));
  assert.deepEqual(await intime(wallet.transfer(order)), order);
});
test('an id used for something else is refused', async () => {
  const { wallet } = open({ a: 100 });
  await intime(wallet.transfer({ id: '1', from: 'a', to: 'b', cents: 10 }));
  await assert.rejects(intime(wallet.transfer({ id: '1', from: 'a', to: 'b', cents: 20 })));
  await assert.rejects(intime(wallet.transfer({ id: '1', from: 'a', to: 'c', cents: 10 })));
  assert.deepEqual(await all(wallet, 'a', 'b', 'c'), [90, 10, 0]);
});
test('nobody spends more than they have', async () => {
  const { wallet } = open({ a: 100 });
  const done = await intime(Promise.allSettled(['b', 'c', 'd'].map((to) => wallet.transfer({ id: to, from: 'a', to, cents: 60 }))));
  assert.equal(done.filter((d) => d.status === 'fulfilled').length, 1);
  assert.equal(await wallet.balance('a'), 40);
});
test('both ways at once', async () => {
  const { wallet } = open({ a: 100, b: 100 });
  await intime(Promise.all([
    wallet.transfer({ id: '1', from: 'a', to: 'b', cents: 10 }),
    wallet.transfer({ id: '2', from: 'b', to: 'a', cents: 25 }),
  ]));
  assert.deepEqual(await all(wallet, 'a', 'b'), [115, 85]);
});
test('to oneself makes no money', async () => {
  const { wallet } = open({ a: 100 });
  await intime(wallet.transfer({ id: '1', from: 'a', to: 'a', cents: 40 })).catch((e) => assert.notEqual(e.message, 'it hangs'));
  assert.equal(await intime(wallet.balance('a')), 100);
});
test('only whole cents, more than none', async () => {
  const { wallet } = open({ a: 100 });
  for (const cents of [-5, 0, 1.5, NaN, Infinity, '10', undefined]) {
    await assert.rejects(intime(wallet.transfer({ id: `x${cents}`, from: 'a', to: 'b', cents })), String(cents));
  }
  assert.deepEqual(await all(wallet, 'a', 'b'), [100, 0]);
});
test('whenever the database fails, no money is lost and it goes on', async () => {
  for (let broken = 1; broken <= 8; broken++) {
    const { store, wallet } = open({ a: 100 });
    const write = store.write.bind(store);
    let calls = 0;
    store.write = (values) => (++calls === broken ? Promise.reject(new Error('down')) : write(values));
    const order = { id: '1', from: 'a', to: ['b', 'c', 'd'], cents: 90 };
    await intime(wallet.share(order)).catch(() => {});
    const now = await all(wallet, 'a', 'b', 'c', 'd');
    assert.ok([JSON.stringify([100, 0, 0, 0]), JSON.stringify([10, 30, 30, 30])].includes(JSON.stringify(now)), `${now}`);
    await intime(wallet.share(order));
    assert.deepEqual(await all(wallet, 'a', 'b', 'c', 'd'), [10, 30, 30, 30]);
  }
});
test('a share leaves no cent over', async () => {
  const { wallet } = open({ a: 200 });
  const order = { id: '1', from: 'a', to: ['b', 'c', 'd'], cents: 200 };
  const answers = await intime(Promise.all([wallet.share(order), wallet.share(order)]));
  answers.forEach((answer) => assert.deepEqual(answer, order));
  assert.deepEqual(await all(wallet, 'a', 'b', 'c', 'd'), [0, 67, 67, 66]);
});
test('a share nobody can pay moves nothing', async () => {
  const { wallet } = open({ a: 100 });
  await assert.rejects(intime(wallet.share({ id: '1', from: 'a', to: ['b', 'c'], cents: 150 })));
  assert.deepEqual(await all(wallet, 'a', 'b', 'c'), [100, 0, 0]);
});
