const DAY = 86_400_000;

/** The day, as YYYY-MM-DD, that `at` (milliseconds) is in for people in `zone`. */
function dayOf(at, zone) {
  const parts = new Intl.DateTimeFormat('en-US', { timeZone: zone, year: 'numeric', month: '2-digit', day: '2-digit' }).formatToParts(at);
  const of = (type) => parts.find((part) => part.type === type).value;
  return `${of('year')}-${of('month')}-${of('day')}`;
}

/** Every day from `first` to `last`, both with it. */
function daysFrom(first, last) {
  const days = [];
  // names of days only: in UTC each has 24 hours
  for (let at = Date.parse(`${first}T00:00:00Z`); at <= Date.parse(`${last}T00:00:00Z`); at += DAY) {
    days.push(new Date(at).toISOString().slice(0, 10));
  }
  return days;
}

module.exports = { dayOf, daysFrom };
