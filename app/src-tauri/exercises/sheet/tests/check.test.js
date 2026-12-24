const test = require('node:test');
const assert = require('node:assert/strict');
const { Sheet } = require('./sheet');

const sheet = (cells) => {
  const s = new Sheet();
  for (const [cell, text] of Object.entries(cells)) s.set(cell, text);
  return s;
};
/** The value of a formula beside these cells; 0 and -0 are the same. */
const value = (formula, cells = {}) => {
  const got = sheet({ ...cells, Z99: formula }).get('Z99');
  return got === 0 ? 0 : got;
};
const all = (cases, cells) => {
  for (const [formula, want] of Object.entries(cases)) assert.equal(value(formula, cells), want, formula);
};

test('cells hold numbers, texts and nothing', () => {
  const s = sheet({ A1: '12', A2: '-0.5', A3: 'one', A4: '7 apples', A5: 'x', A6: 'y' });
  s.set('A6', '');
  assert.deepEqual(['A1', 'A2', 'A3', 'A4', 'A5', 'A6', 'B1'].map((c) => s.get(c)), [12, -0.5, 'one', '7 apples', 'x', '', '']);
  assert.equal(s.text('A1'), '12');
  assert.equal(s.text('A6'), '');
});

test('what binds most goes first', () => {
  all({
    '=2^3^2': 64, '=-2^2': 4, '=2^-1': 0.5, '=--3': 3, '=2*-3': -6, '=1-2-3': -4, '=12/2/3': 2, '=1+2*3^2': 19,
    '=(1+2)*3': 9, '=1&2+3': '15', '=1+1=2': 1, '=3>2>1': 0, '=1<2': 1, '= 1 + 2 ': 3, '=0.1+0.2': 0.1 + 0.2,
  });
});

test('texts, empty cells and joining', () => {
  const cells = { A1: 'x', A2: '5' };
  all({
    '="a ""b"" c"': 'a "b" c', '=""': '', '=A1&B9&A2': 'x5', '=B9': 0, '=B9+1': 1, '=A1': 'x', '=A1+1': '#VALUE!',
    '=-A1': '#VALUE!', '="5"+1': '#VALUE!', '=A1="x"': '#VALUE!', '=""+1': '#VALUE!', '="A1"&a2': 'A15', '=(-8)^0.5': '#VALUE!',
  }, cells);
});

test('functions', () => {
  const cells = { A1: '3', A2: 'x', B1: '-1', B2: '="7"', B3: '=1+1' };
  all({
    '=SUM(A1:B3)': 4, '=sum(b3:a1)': 4, '=SUM(B1:A3, 10)': 14, '=COUNT(A1:B9)': 3, '=MIN(A1:B3)': -1, '=MAX(B1)': -1,
    '=MAX(C1:C5)': 0, '=MIN(A2)': 0, '=SUM(A2)': 0, '=SUM("1")': '#VALUE!', '=COUNT(C1)': 0,
    '=COUNT(C1+0)': 1, '=IF(A1>2,"yes","no")': 'yes', '=IF(C1,1,2)': 2, '=IF(-1,1,1/0)': 1, '=IF(A2,1,2)': '#VALUE!',
    '=IF(0,1/0,A2)': 'x', '=(A2)': 'x', '=IF(1,C1,1)': 0, '=SUM( A1 : A2 ,1)': 4, '=MIN(3,2)+MAX(3,2)': 5,
  }, cells);
});

test('a formula that is not written well is an error, whatever it uses', () => {
  for (const formula of [
    '=', '=1+', '=A1:A2', '=SUM()', '=SUM(1,)', '=IF(1,2)', '=IF(1,2,3,4)', '=IF(A1:A2,1,2)', '=FOO(1)', '=SUM', '=1 2', '=(1',
    '="a', '=A0', '=AA1', '=+1', '=1..2', '=.5', '=1/0+', '=SUM(A1:A2+1)', '=Z99+', '=1<=2', '=toString(1)',
  ]) assert.equal(value(formula), '#ERROR!', formula);
});

test('errors go on, the first one from the left', () => {
  const cells = { A1: '=1/0', A2: '="x"+1', A3: '=A3', B1: '=+' };
  all({
    '=A1+A2': '#DIV/0!', '=A2+A1': '#VALUE!', '=A2&A1': '#VALUE!', '=A1+A3': '#CYCLE!', '=SUM(A2:A3,A1)': '#CYCLE!',
    '=SUM(A2,A1)': '#VALUE!', '=SUM(A1:B2)': '#DIV/0!', '=SUM(B1:A2)': '#DIV/0!', '=COUNT(A2)': '#VALUE!', '=B1': '#ERROR!',
    '=IF(A1,1,2)': '#DIV/0!', '=0/0': '#DIV/0!', '=0^-1': '#VALUE!', '=1/C9': '#DIV/0!',
  }, cells);
});

test('a cell needs itself only when it is worked out with it', () => {
  const s = sheet({ A1: '=B1', B1: '=C1+1', C1: '=A1', D1: '=C1', E1: '=IF(F1,E1,5)', G1: '=1/0+H1', H1: '=G1', I1: '=SUM(I1:I3)' });
  for (const cell of ['D1', 'A1', 'B1', 'C1', 'G1', 'H1', 'I1']) assert.equal(s.get(cell), '#CYCLE!', cell);
  assert.equal(s.get('E1'), 5);
  s.set('F1', '1');
  assert.equal(s.get('E1'), '#CYCLE!');
  s.set('C1', '1');
  assert.deepEqual([s.get('D1'), s.get('A1')], [1, 2]);
});

test('formulas keep meaning the same cells when rows move', () => {
  const after = (formula, change) => {
    const s = sheet({ Z1: formula });
    change(s);
    return s.text('Z1');
  };
  const insert = (n) => (s) => s.insertRow(n);
  const remove = (n) => (s) => s.deleteRow(n);
  for (const [formula, change, want] of [
    ['= a5 + B4*sum( c5 : C9 )', insert(5), '= a6 + B4*sum( c6 : C10 )'],
    ['=SUM(A3:A9)', insert(9), '=SUM(A3:A10)'],
    ['=SUM(A3:A9)', insert(10), '=SUM(A3:A9)'],
    ['="A5"&A5', insert(2), '="A5"&A6'],
    ['A5', insert(2), 'A5'],
    ['=A5+', insert(2), '=A5+'],
    ['=SUM(A5:A7)', remove(5), '=SUM(A5:A6)'],
    ['=SUM(A5:A7)', remove(7), '=SUM(A5:A6)'],
    ['=SUM(A7:B5)', remove(7), '=SUM(A6:B5)'],
    ['=SUM(A7:B5)', remove(5), '=SUM(A6:B5)'],
    ['=SUM(A5:A7)', remove(2), '=SUM(A4:A6)'],
    ['=SUM(A5 : c5, 1)', remove(5), '=SUM(#REF!, 1)'],
    ['=a5 +A6', remove(5), '=#REF! +A5'],
  ]) assert.equal(after(formula, change), want, formula);
});

test('cells move with their rows, and what was deleted stays gone', () => {
  const s = sheet({ A1: '1', A2: '2', A3: '3', B1: '=SUM(A1:A3)', C1: '=A2*10', C4: '=B1' });
  s.insertRow(2);
  assert.deepEqual([s.get('A2'), s.get('A3'), s.get('B1'), s.get('C1'), s.get('C5')], ['', 2, 6, 20, 6]);
  s.set('A2', '4');
  assert.equal(s.get('B1'), 10);
  s.deleteRow(3);
  assert.deepEqual([s.get('A3'), s.get('B1'), s.get('C1'), s.get('C4')], [3, 8, '#REF!', 8]);
  s.insertRow(3);
  assert.deepEqual([s.text('C1'), s.get('C1')], ['=#REF!*10', '#REF!']);
});

test('everything can be taken back, in order', () => {
  const s = sheet({ A1: '1', A2: '=A1', B2: '=A2+1' });
  s.set('A1', '');
  s.deleteRow(1);
  s.insertRow(1);
  s.set('A2', '9');
  assert.equal(s.get('B2'), 10);
  const seen = [];
  while (s.undo()) seen.push([s.text('A1'), s.text('A2'), s.get('B2')]);
  assert.deepEqual(seen, [
    ['', '=#REF!', '#REF!'], ['=#REF!', '', ''], ['', '=A1', 1], ['1', '=A1', 2], ['1', '=A1', ''], ['1', '', ''], ['', '', ''],
  ]);
  assert.equal(s.undo(), false);
  s.set('A1', '5');
  assert.equal(s.get('A1'), 5);
});

test('long and wide needs are no trouble', { timeout: 20000 }, () => {
  const s = new Sheet();
  s.set('A1', '1');
  for (let i = 2; i <= 20000; i++) s.set(`A${i}`, `=A${i - 1}+1`);
  assert.equal(s.get('A20000'), 20000);
  s.set('A1', '=A20000');
  assert.equal(s.get('A10000'), '#CYCLE!');
  s.set('B1', '1');
  for (let i = 2; i <= 60; i++) s.set(`B${i}`, `=B${i - 1}+B${i - 1}`);
  assert.equal(s.get('B60'), 2 ** 59);
});
