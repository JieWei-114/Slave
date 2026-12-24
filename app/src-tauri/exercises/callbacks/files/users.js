const users = { 1: { id: 1, name: 'Aina', boss: 2 }, 2: { id: 2, name: 'Wei', boss: null }, 3: { id: 3, name: 'Ravi', boss: 2 } };

/** Old: gives (error, user). To be removed. */
exports.fetchUser = (id, done) => setImmediate(() => (users[id] ? done(null, users[id]) : done(new Error(`no user ${id}`))));

/** New: a promise; it rejects when there is no such user. */
exports.getUser = async (id) => {
  if (!users[id]) throw new Error(`no user ${id}`);
  return users[id];
};
