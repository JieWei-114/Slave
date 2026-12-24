const { fetchUser } = require('./users');

/** A user that is not there is greeted as a guest. */
exports.greet = (id) =>
  new Promise((resolve) => {
    fetchUser(id, (error, user) => resolve(error ? 'Hello, guest' : `Hello, ${user.name}`));
  });
