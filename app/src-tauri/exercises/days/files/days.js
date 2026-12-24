const DAY = 86_400_000;

/** The day, as YYYY-MM-DD, that `at` (milliseconds) is in for people in `zone`. */
function dayOf(at, zone) {
  const local = new Date(new Date(at).toLocaleString('en-US', { timeZone: zone }));
  return local.toISOString().slice(0, 10);
}

/** Every day from `first` to `last`, both with it. */
function daysFrom(first, last) {
  const days = [];
  for (let at = new Date(`${first}T00:00:00`).getTime(); at <= new Date(`${last}T00:00:00`).getTime(); at += DAY) {
    days.push(new Date(at).toISOString().slice(0, 10));
  }
  return days;
}

module.exports = { dayOf, daysFrom };
