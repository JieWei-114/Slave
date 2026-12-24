const test = require('node:test');
const assert = require('node:assert');
const { execFileSync } = require('node:child_process');

// what this computer calls its own time must not matter
if (!process.env.ZONE_TRIED) {
  for (const TZ of ['UTC', 'Asia/Kuala_Lumpur', 'America/New_York']) {
    test(`on a computer in ${TZ}`, () => {
      const env = { ...process.env, TZ, ZONE_TRIED: '1' };
      delete env.NODE_TEST_CONTEXT;
      execFileSync(process.execPath, ['--test', __filename], { env, stdio: 'pipe' });
    });
  }
} else {
  const { dayOf, daysFrom } = require('./days');
  const { Sales } = require('./sales');
  const KL = 'Asia/Kuala_Lumpur';
  const at = (text) => Date.parse(text);
  const sale = (id, version, when, cents) => ({ id, version, at: at(when), cents });

  test('the day is the one people there have', () => {
    assert.equal(dayOf(at('2026-03-01T15:59:59Z'), KL), '2026-03-01');
    assert.equal(dayOf(at('2026-03-01T16:00:00Z'), KL), '2026-03-02');
    assert.equal(dayOf(at('2026-01-01T04:59:00Z'), 'America/New_York'), '2025-12-31');
    assert.equal(dayOf(at('2026-07-01T04:00:00Z'), 'America/New_York'), '2026-07-01');
  });
  test('no day is left out or there twice when clocks change', () => {
    assert.deepEqual(daysFrom('2026-03-07', '2026-03-10'), ['2026-03-07', '2026-03-08', '2026-03-09', '2026-03-10']);
    assert.deepEqual(daysFrom('2026-10-31', '2026-11-03'), ['2026-10-31', '2026-11-01', '2026-11-02', '2026-11-03']);
    assert.deepEqual(daysFrom('2026-02-28', '2026-02-28'), ['2026-02-28']);
  });

  const events = [
    sale('a', 1, '2026-03-01T01:00:00Z', 100),
    sale('a', 2, '2026-03-01T17:00:00Z', 150),
    sale('b', 1, '2026-03-01T02:00:00Z', 70),
    { id: 'b', version: 2, deleted: true },
    sale('c', 1, '2026-03-03T17:00:00Z', 5),
  ];
  const right = [
    { day: '2026-03-01', cents: 0, sales: 0 },
    { day: '2026-03-02', cents: 150, sales: 1 },
    { day: '2026-03-03', cents: 0, sales: 0 },
    { day: '2026-03-04', cents: 5, sales: 1 },
  ];
  const orders = (list) => (list.length < 2 ? [list] : list.flatMap((x, n) => orders(list.toSpliced(n, 1)).map((rest) => [x, ...rest])));

  test('in any order, and each more than once', () => {
    for (const order of orders(events)) {
      const sales = new Sales(KL);
      for (const event of [...order, ...order]) sales.take(event);
      assert.deepEqual(sales.report('2026-03-01', '2026-03-04'), right);
    }
  });
  test('it goes on after a restart at any moment', () => {
    for (const order of [events, events.toReversed()]) {
      for (let n = 0; n <= order.length; n++) {
        let sales = new Sales(KL);
        order.slice(0, n).forEach((event) => sales.take(event));
        sales = Sales.load(sales.save());
        order.forEach((event) => sales.take(event));
        assert.deepEqual(sales.report('2026-03-01', '2026-03-04'), right);
      }
    }
  });
  test('a sale that was deleted may come back', () => {
    const sales = new Sales(KL);
    [...events, sale('b', 3, '2026-03-01T02:00:00Z', 80)].forEach((event) => sales.take(event));
    assert.deepEqual(sales.report('2026-03-01', '2026-03-01'), [{ day: '2026-03-01', cents: 80, sales: 1 }]);
  });
}
