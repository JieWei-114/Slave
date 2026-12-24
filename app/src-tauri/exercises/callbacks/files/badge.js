const load = require('./users').fetchUser;

/** Calls back with (error, badge): its own callers are not changed yet. */
exports.badge = (id, done) => load(id, (error, user) => (error ? done(error) : done(null, `[${user.id}] ${user.name}`)));
