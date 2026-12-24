const { getUser } = require('./users');
exports.greet = (id) => getUser(id).then((user) => `Hello, ${user.name}`, () => 'Hello, guest');
