/**
 * Keeps what `load(key)` gave for `ttl` milliseconds.
 * get(key): the value, loaded if it is not there or too old.
 * drop(key): the value has changed; whoever asks from now on gets the new one.
 */
class Cache {
  constructor(load, ttl, now = Date.now) {
    this.load = load;
    this.ttl = ttl;
    this.now = now;
    this.entries = new Map();
  }

  async get(key) {
    const entry = this.entries.get(key);
    if (entry && this.now() - entry.at < this.ttl) return entry.value;
    const at = this.now();
    const value = await this.load(key);
    if (value) this.entries.set(key, { value, at });
    return value;
  }

  drop(key) {
    this.entries.delete(key);
  }
}

module.exports = { Cache };
