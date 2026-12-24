/**
 * One page of the orders, newest first.
 * `cursor` is what the page before gave as `next`; `next` is null on the last page.
 */
exports.page = (orders, { size, cursor }) => {
  const sorted = [...orders].sort((a, b) => b.at - a.at);
  const rest = cursor ? sorted.filter((o) => o.at < Number(cursor)) : sorted;
  const items = rest.slice(0, size);
  const next = items.length === size ? String(items[items.length - 1].at) : null;
  return { items, next };
};
