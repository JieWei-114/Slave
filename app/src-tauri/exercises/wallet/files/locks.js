/** withLock(keys, work): runs `work` while nobody else works with any of these keys. */
class Locks {
  constructor() {
    this.held = new Map();
  }

  async withLock(keys, work) {
    const releases = [];
    for (const key of keys) {
      while (this.held.has(key)) await this.held.get(key);
      let release;
      this.held.set(key, new Promise((resolve) => (release = resolve)));
      releases.push(() => {
        this.held.delete(key);
        release();
      });
    }
    const result = await work();
    releases.forEach((release) => release());
    return result;
  }
}

module.exports = { Locks };
