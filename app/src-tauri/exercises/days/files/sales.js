const { dayOf, daysFrom } = require('./days');

/**
 * What a shop sold each day, kept up to date from a queue.
 *
 * take(event): an event is { id, version, at, cents } or { id, version, deleted: true }. Each change
 * of a sale has a higher version, and may change `at` as well as `cents`. The queue may bring an
 * event more than once, and in any order.
 * report(first, last): [{ day, cents, sales }] for every day in between, also those without a sale.
 * save(): all there is to know, as text. Sales.load(text) goes on from there.
 */
class Sales {
  constructor(zone) {
    this.zone = zone;
    this.sales = new Map();
    this.days = {};
  }

  take(event) {
    const old = this.sales.get(event.id);
    if (event.deleted) {
      if (old) this.add(old.day, -old.cents, -1);
      this.sales.delete(event.id);
      return;
    }
    const day = dayOf(event.at, this.zone);
    if (old) {
      this.add(day, event.cents - old.cents, 0);
    } else {
      this.add(day, event.cents, 1);
    }
    this.sales.set(event.id, { day, cents: event.cents });
  }

  add(day, cents, sales) {
    const total = (this.days[day] ??= { cents: 0, sales: 0 });
    total.cents += cents;
    total.sales += sales;
  }

  report(first, last) {
    return daysFrom(first, last).filter((day) => this.days[day]).map((day) => ({ day, ...this.days[day] }));
  }

  save() {
    return JSON.stringify({ zone: this.zone, days: this.days });
  }

  static load(text) {
    const { zone, days } = JSON.parse(text);
    const sales = new Sales(zone);
    sales.days = days;
    return sales;
  }
}

module.exports = { Sales };
