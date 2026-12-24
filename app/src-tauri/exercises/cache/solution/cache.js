class Cache {
  constructor(load, ttl, now = Date.now) {
    Object.assign(this, { load, ttl, now, entries: new Map() });
  }

  get(key) {
    const old = this.entries.get(key);
    if (old && (old.at === null || this.now() - old.at < this.ttl)) return old.value;
    const entry = { at: null };
    this.entries.set(key, entry);
    entry.value = (async () => this.load(key))().then(
      (value) => {
        entry.at = this.now();
        return value;
      },
      (error) => {
        if (this.entries.get(key) === entry) this.entries.delete(key);
        throw error;
      },
    );
    return entry.value;
  }

  drop(key) {
    this.entries.delete(key);
  }
}

module.exports = { Cache };
