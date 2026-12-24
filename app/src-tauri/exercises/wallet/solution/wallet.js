const { isDeepStrictEqual } = require('node:util');
const { Locks } = require('./locks');

/**
 * Money is in whole cents. An account that was never used has 0. An amount to move is a whole number
 * of cents, more than 0; anything else is refused.
 *
 * transfer({ id, from, to, cents }): moves money and gives { id, from, to, cents }. The caller sends
 * the same transfer again, with the same id, when it did not hear an answer: it is done once, and
 * every answer is the same. An id that was used for another transfer is refused.
 * share({ id, from, to: [names], cents }): moves cents to all of them in equal parts; what cannot be
 * divided goes to the first ones, a cent each. All get theirs, or nobody does.
 * balance(name): the cents an account has.
 */
class Wallet {
  constructor(store) {
    this.store = store;
    this.locks = new Locks();
  }

  async balance(name) {
    return (await this.store.get(`account:${name}`)) ?? 0;
  }

  async transfer({ id, from, to, cents }) {
    return this.move({ id, from, to, cents }, [[to, cents]]);
  }

  async share({ id, from, to, cents }) {
    if (!to.length) throw new Error('nobody to share with');
    const part = Math.floor(cents / to.length);
    const rest = cents - part * to.length;
    return this.move({ id, from, to, cents }, to.map((name, n) => [name, part + (n < rest ? 1 : 0)]));
  }

  async move(order, parts) {
    const { id, from, cents } = order;
    if (!Number.isSafeInteger(cents) || cents <= 0) throw new Error('not an amount');
    const accounts = [from, ...parts.map(([name]) => name)].map((name) => `account:${name}`);
    return this.locks.withLock([`transfer:${id}`, ...accounts], async () => {
      const done = await this.store.get(`transfer:${id}`);
      if (done) {
        if (!isDeepStrictEqual(done, order)) throw new Error('this id was used for another transfer');
        return done;
      }
      const after = new Map([[from, await this.balance(from)]]);
      if (after.get(from) < cents) throw new Error('not enough money');
      after.set(from, after.get(from) - cents);
      for (const [name, part] of parts) after.set(name, (after.get(name) ?? (await this.balance(name))) + part);
      const values = Object.fromEntries([...after].map(([name, value]) => [`account:${name}`, value]));
      await this.store.write({ ...values, [`transfer:${id}`]: order });
      return order;
    });
  }
}

module.exports = { Wallet };
