const { getUser } = require('./users');
exports.team = async (ids) => {
  const found = await Promise.allSettled(ids.map(getUser));
  return found.flatMap((f) => (f.status === 'fulfilled' ? [f.value.name] : []));
};
