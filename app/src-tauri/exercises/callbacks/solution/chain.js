const { getUser } = require('./users');
exports.chain = async (id) => {
  const names = [];
  for (let at = id; at; ) {
    const user = await getUser(at);
    names.push(user.name);
    at = user.boss;
  }
  return names;
};
