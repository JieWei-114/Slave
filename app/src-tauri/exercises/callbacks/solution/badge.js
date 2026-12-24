const { getUser } = require('./users');
exports.badge = (id, done) => {
  getUser(id).then((user) => done(null, `[${user.id}] ${user.name}`), done);
};
