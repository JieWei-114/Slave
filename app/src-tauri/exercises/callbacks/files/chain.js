const { fetchUser } = require('./users');

/** The names from a user up to the top. */
exports.chain = (id) =>
  new Promise((resolve, reject) => {
    const names = [];
    const next = (at) =>
      fetchUser(at, (error, user) => {
        if (error) return reject(error);
        names.push(user.name);
        if (user.boss) next(user.boss);
        else resolve(names);
      });
    next(id);
  });
