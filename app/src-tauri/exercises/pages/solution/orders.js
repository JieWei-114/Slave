const newer = (a, b) => b.at - a.at || (a.id < b.id ? 1 : a.id > b.id ? -1 : 0);
exports.page = (orders, { size, cursor }) => {
  const sorted = [...orders].sort(newer);
  const last = cursor && JSON.parse(cursor);
  const rest = last ? sorted.filter((o) => newer(last, o) < 0) : sorted;
  const items = rest.slice(0, size);
  const end = items.at(-1);
  return { items, next: rest.length > size ? JSON.stringify({ at: end.at, id: end.id }) : null };
};
