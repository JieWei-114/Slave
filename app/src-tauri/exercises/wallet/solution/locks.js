/** withLock(keys, work): runs `work` while nobody else works with any of these keys. */
class Locks {
  constructor() {
    this.held = new Map();
  }

  async withLock(keys, work) {
    const releases = [];
    // in one order for all, each once: nobody waits in a circle, or for themselves
    for (const key of [...new Set(keys)].sort()) {
      while (this.held.has(key)) await this.held.get(key);
      let release;
      this.held.set(key, new Promise((resolve) => (release = resolve)));
      releases.push(() => {
        this.held.delete(key);
        release();
      });
    }
    try {
      return await work();
    } finally {
      releases.forEach((release) => release());
    }
  }
}

module.exports = { Locks };
