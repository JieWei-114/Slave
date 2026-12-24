// A stock record: { sku, qty, shelf }. qty is what lies on the shelf.
const stock = [
  { sku: 'tea', qty: 40, shelf: 'A1' },
  { sku: 'mug', qty: 3, shelf: 'B2' },
  { sku: 'tin', qty: 12, shelf: 'A3' },
];

exports.record = (sku) => ({ ...stock.find((s) => s.sku === sku) });

exports.missing = (order) =>
  order.lines.filter((line) => line.quantity > stock.find((s) => s.sku === line.sku).qty).map((line) => line.sku);
