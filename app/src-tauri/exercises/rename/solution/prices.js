const prices = { tea: 450, mug: 1900, tin: 1200 };

exports.price = (sku) => prices[sku];

// ten or more of one thing: 10% off that line
exports.linePrice = (line) => {
  const full = prices[line.sku] * line.quantity;
  return line.quantity >= 10 ? Math.round(full * 0.9) : full;
};
