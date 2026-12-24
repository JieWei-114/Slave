const { find, total } = require('./orders');

exports.getOrder = (id) => {
  const order = find(id);
  if (!order) return { status: 404 };
  const lines = order.lines.map((l) => ({ sku: l.sku, quantity: l['quantity'] }));
  return { status: 200, body: { id, lines, total: total(order) } };
};

exports.checkOrder = (body) => {
  const bad = (body.lines ?? []).filter((l) => !Number.isInteger(l.quantity) || l.quantity < 1);
  return bad.length ? { status: 400, error: `quantity must be 1 or more: ${bad.map((l) => l.sku).join(', ')}` } : { status: 200 };
};
