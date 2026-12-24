/** Stands for the database: every call takes time and may fail. */
class Store {
  constructor(values = {}) {
    this.values = new Map(Object.entries(values));
  }

  async get(key) {
    await new Promise(setImmediate);
    return structuredClone(this.values.get(key));
  }

  async set(key, value) {
    return this.write({ [key]: value });
  }

  /** All of them, or none when it fails. */
  async write(values) {
    await new Promise(setImmediate);
    for (const [key, value] of Object.entries(values)) this.values.set(key, structuredClone(value));
  }
}

module.exports = { Store };
