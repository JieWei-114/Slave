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
    if (old && old.version >= event.version) return;
    if (old?.day) this.add(old.day, -old.cents, -1);
    const { id, version, cents } = event;
    if (event.deleted) {
      // remembered: an older version may still come
      this.sales.set(id, { version });
      return;
    }
    const day = dayOf(event.at, this.zone);
    this.add(day, cents, 1);
    this.sales.set(id, { version, day, cents });
  }

  add(day, cents, sales) {
    const total = (this.days[day] ??= { cents: 0, sales: 0 });
    total.cents += cents;
    total.sales += sales;
  }

  report(first, last) {
    return daysFrom(first, last).map((day) => ({ day, cents: 0, sales: 0, ...this.days[day] }));
  }

  save() {
    return JSON.stringify({ zone: this.zone, days: this.days, sales: [...this.sales] });
  }

  static load(text) {
    const { zone, days, sales: known } = JSON.parse(text);
    const sales = new Sales(zone);
    sales.days = days;
    sales.sales = new Map(known);
    return sales;
  }
}

module.exports = { Sales };
