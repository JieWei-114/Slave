const test = require('node:test');
const assert = require('node:assert');
const read = (name) => JSON.parse(require('node:fs').readFileSync(name, 'utf8'));
const en = read('en.json');
const zh = read('zh.json');
const places = (text) => (text.match(/\{\w+/g) ?? []).sort();

test('the same keys in the same order', () => assert.deepEqual(Object.keys(zh), Object.keys(en)));
for (const [key, text] of Object.entries(en)) {
  test(key, () => {
    const own = zh[key];
    assert.match(own, /\p{Script=Han}/u);
    if (key === 'cart.items') return assert.match(own, /^\{count, plural,.*other \{.*#.*\}\}$/);
    assert.deepEqual(places(own), places(text));
    assert.equal(own.includes('\n'), text.includes('\n'));
    const words = own.replace(/<[^>]*>|\{[^}]*\}/g, '');
    assert.doesNotMatch(words, /[A-Za-z]{2,}/, 'left in English');
  });
}
test('the link still works', () => assert.match(zh['cart.empty'], /<a href="\/shop">[^<]+<\/a>/));
