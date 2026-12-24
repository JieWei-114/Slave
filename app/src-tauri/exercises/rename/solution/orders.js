const orders = require('./data/orders.json');
const { price } = require('./prices');

const find = (id) => orders.find((o) => o.id === id);

const total = (order) => order.lines.reduce((sum, { sku, quantity }) => sum + price(sku) * quantity, 0);

module.exports = { find, total };
