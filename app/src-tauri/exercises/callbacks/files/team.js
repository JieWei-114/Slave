const users = require('./users');

/** The names in the order asked for; those not found are left out. */
exports.team = (ids) =>
  new Promise((resolve) => {
    const names = [];
    let left = ids.length;
    if (!left) resolve([]);
    ids.forEach((id, at) =>
      users.fetchUser(id, (error, user) => {
        if (!error) names[at] = user.name;
        if (--left === 0) resolve(names.filter(Boolean));
      }),
    );
  });
