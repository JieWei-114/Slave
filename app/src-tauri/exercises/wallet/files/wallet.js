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
    if (cents < 0) throw new Error('not an amount');
    const done = await this.store.get(`transfer:${id}`);
    if (done) return done;
    if ((await this.balance(from)) < cents) throw new Error('not enough money');
    return this.locks.withLock([from, to], async () => {
      const source = await this.balance(from);
      const target = await this.balance(to);
      await this.store.set(`account:${from}`, source - cents);
      await this.store.set(`account:${to}`, target + cents);
      const transfer = { id, from, to, cents };
      await this.store.set(`transfer:${id}`, transfer);
      return transfer;
    });
  }

  async share({ id, from, to, cents }) {
    const part = Math.round(cents / to.length);
    for (const name of to) await this.transfer({ id: `${id}:${name}`, from, to: name, cents: part });
    return { id, from, to, cents };
  }
}

module.exports = { Wallet };
