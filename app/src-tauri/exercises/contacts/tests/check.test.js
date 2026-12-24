const test = require('node:test');
const assert = require('node:assert');
const read = () => JSON.parse(require('node:fs').readFileSync('contacts.json', 'utf8'));

test('everyone once, with what holds now', () =>
  assert.deepEqual(read(), [
    { name: 'Nurul Aina binti Hassan', phone: '+60192223344', email: 'nurul.aina@example.com', joined: '2025-02-03' },
    { name: 'Ravi Kumar', phone: '+60178881234', email: 'ravi@work.example', joined: '2025-03-14' },
    { name: 'Tan Wei Ming', phone: '+60377889900', email: null, joined: '2025-03-14' },
  ]));
