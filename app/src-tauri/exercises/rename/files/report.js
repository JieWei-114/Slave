const LINE_COLUMNS = ['sku', 'qty'];

exports.csv = (order) =>
  [LINE_COLUMNS.join(','), ...order.lines.map((line) => LINE_COLUMNS.map((c) => line[c]).join(','))].join('\n');
