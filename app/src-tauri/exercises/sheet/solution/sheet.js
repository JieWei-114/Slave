/**
 * A sheet of cells: a column A to Z and a row from 1 on, with no last row. `cell` is such as 'B12'.
 *
 * set(cell, text): '' empties it. A text such as 12, -3 or 0.5 is a number, one that begins with =
 *   a formula, any other a text.
 * text(cell): what was set, formulas as insertRow and deleteRow left them; '' when empty.
 * get(cell): its value: a number, a text, '' when empty, or one of the errors below.
 * insertRow(n): a new empty row n; what was in row n and below moves down.
 * deleteRow(n): row n is gone; what was below moves up.
 * undo(): takes back the last set, insertRow or deleteRow not taken back yet, as often as there are
 *   any. Gives whether there was one.
 *
 * Formulas. In any case (=sum(a1) is =SUM(A1)), with spaces between any two parts:
 *   numbers (12, 0.5), texts ("a ""b"" c" is a "b" c), cells (B12), ( ), and from what binds most:
 *   -x, then ^, then * and /, then + and -, then & (joins as text), then = < > (give 1 or 0).
 *   All of two sides go from left to right: 2^3^2 is 64. -2^2 is 4, and 2^-1 is 0.5.
 *   SUM, MIN, MAX and COUNT of one or more arguments, IF(condition, then, else).
 *   A range (A1:B3, its corners in any order) stands only as an argument of SUM, MIN, MAX or COUNT.
 *   -x, the two sides of all signs but &, and the condition of IF need numbers: there an empty cell
 *   is 0 and a text is #VALUE!. For & an empty cell is '' and a number is written as String(number).
 *   Texts and cells that stand alone, in ( ) or as a side of IF keep their value: =A1, =(A1) and
 *   =IF(1,A1,0) give a text when A1 is one. A formula whose value is an empty cell is 0.
 *   A range or a cell that is itself an argument of SUM, MIN, MAX or COUNT: cells whose value is a
 *   text and empty cells are passed over. Every other argument needs a number. MIN and MAX of no numbers are 0.
 *   IF: 0 is no, every other number is yes. Only the side it takes is worked out.
 *
 * Errors, which are values as well:
 *   #ERROR!  the formula is not written as above. Nothing else is looked at.
 *   #CYCLE!  to work the cell out, its own value is needed, or that of a cell which is #CYCLE!.
 *   #DIV/0!  divided by 0.
 *   #VALUE!  a text where a number is needed, or a result that is not a finite number.
 *   #REF!    a cell that was deleted.
 *   What uses an error gives that error; of several #CYCLE! if it is among them, else the first
 *   from the left (in a range: row by row). Both sides and all arguments are always worked out,
 *   except in IF.
 *
 * Rows that move: every formula keeps meaning the same cells. Its text changes only where a row
 *   number does; spaces and small letters stay. A range grows and shrinks with the rows between its
 *   corners; when a corner's row is deleted, the range ends at the next row still inside it. A cell
 *   that was deleted, or a range of which no row is left, is written #REF! from then on, also in the
 *   text. A formula that is #ERROR! stays as it is.
 *
 * 20,000 cells that each need the one before must work, and cells that need others many times over
 * must not take long.
 */
const PART = /\s*(?:(\d+(?:\.\d+)?)|"((?:[^"]|"")*)"|(#REF!)|([A-Za-z][1-9]\d*)(?![A-Za-z0-9])|([A-Za-z]+)(?![A-Za-z0-9])|([-+*/^&=<>(),:]))/y;
const LEVELS = [['=', '<', '>'], ['&'], ['+', '-'], ['*', '/'], ['^']];
const LISTS = {
  SUM: (all) => all.reduce((a, b) => a + b, 0),
  MIN: (all) => all.reduce((a, b) => Math.min(a, b), all[0] ?? 0),
  MAX: (all) => all.reduce((a, b) => Math.max(a, b), all[0] ?? 0),
  COUNT: (all) => all.length,
};

class Bad {
  constructor(name) {
    this.name = name;
  }
}

/** The parts of a formula with where they stand, or null when it has others. */
function split(text) {
  const parts = [];
  const end = text.trimEnd().length;
  PART.lastIndex = 1;
  while (PART.lastIndex < end) {
    const m = PART.exec(text);
    if (!m) return null;
    const kind = ['number', 'text', 'ref', 'cell', 'name', 'sign'].find((_, i) => m[i + 1] !== undefined);
    const raw = m[0].trimStart();
    parts.push({ kind, raw, up: raw.toUpperCase(), start: PART.lastIndex - raw.length, end: PART.lastIndex });
  }
  return parts;
}

/** The formula as a tree, or null when it is not written well. */
function parse(text) {
  const parts = split(text);
  if (!parts) return null;
  let at = 0;
  const fail = () => {
    throw new Bad('#ERROR!');
  };
  const sign = (s) => parts[at]?.kind === 'sign' && parts[at].raw === s && ++at > 0;
  const need = (s) => sign(s) || fail();
  const level = (n) => {
    if (n === LEVELS.length) return minus();
    let left = level(n + 1);
    for (;;) {
      const op = LEVELS[n].find(sign);
      if (!op) return left;
      left = { op, left, right: level(n + 1) };
    }
  };
  const minus = () => (sign('-') ? { op: 'minus', right: minus() } : one());
  const one = () => {
    const part = parts[at++] ?? fail();
    if (part.kind === 'number') return { value: Number(part.raw) };
    if (part.kind === 'text') return { value: part.raw.slice(1, -1).replaceAll('""', '"') };
    if (part.kind === 'ref') return { value: new Bad('#REF!') };
    if (part.kind === 'cell') return { cell: part.up };
    if (part.kind === 'name') return call(part.up);
    if (part.raw !== '(') fail();
    const inner = level(0);
    need(')');
    return inner;
  };
  const argument = () => {
    const [a, colon, b] = parts.slice(at, at + 3);
    if (a?.kind !== 'cell' || colon?.raw !== ':' || b?.kind !== 'cell') return level(0);
    at += 3;
    return { from: a.up, to: b.up };
  };
  const call = (name) => {
    if (name !== 'IF' && !Object.hasOwn(LISTS, name)) fail();
    need('(');
    const args = [];
    do args.push(name === 'IF' ? level(0) : argument());
    while (sign(','));
    need(')');
    if (name === 'IF' && args.length !== 3) fail();
    return { call: name, args };
  };
  try {
    const tree = level(0);
    return at === parts.length ? tree : null;
  } catch (e) {
    if (e instanceof Bad) return null;
    throw e;
  }
}

const row = (cell) => Number(cell.slice(1));

function number(value) {
  if (value instanceof Bad || typeof value === 'number') return value;
  return value === null ? 0 : new Bad('#VALUE!');
}

const worst = (values) => {
  const bad = values.filter((v) => v instanceof Bad);
  return bad.find((v) => v.name === '#CYCLE!') ?? bad[0];
};
const finite = (n) => (Number.isFinite(n) ? n : new Bad('#VALUE!'));

/** Works a tree out. Asks for a cell by yielding its name; an empty cell is null. */
function* work(tree) {
  if ('value' in tree) return tree.value;
  if (tree.cell) return yield tree.cell;
  if (tree.call === 'IF') {
    const condition = number(yield* work(tree.args[0]));
    if (condition instanceof Bad) return condition;
    return yield* work(tree.args[condition === 0 ? 2 : 1]);
  }
  if (tree.call) {
    const all = [];
    for (const arg of tree.args) {
      if (arg.from) {
        const [top, bottom] = [row(arg.from), row(arg.to)].sort((a, b) => a - b);
        const [first, last] = [arg.from.charCodeAt(0), arg.to.charCodeAt(0)].sort((a, b) => a - b);
        const cells = yield { top, bottom, first, last };
        for (const cell of cells) all.push(yield cell);
      } else if (arg.cell) all.push(yield arg.cell);
      else all.push(number(yield* work(arg)));
    }
    return worst(all) ?? finite(LISTS[tree.call](all.filter((v) => typeof v === 'number')));
  }
  if (tree.op === 'minus') {
    const right = number(yield* work(tree.right));
    return right instanceof Bad ? right : -right;
  }
  let left = yield* work(tree.left);
  let right = yield* work(tree.right);
  if (tree.op !== '&') [left, right] = [number(left), number(right)];
  const bad = worst([left, right]);
  if (bad) return bad;
  switch (tree.op) {
    case '&':
      return String(left ?? '') + String(right ?? '');
    case '=':
      return Number(left === right);
    case '<':
      return Number(left < right);
    case '>':
      return Number(left > right);
    case '+':
      return finite(left + right);
    case '-':
      return finite(left - right);
    case '*':
      return finite(left * right);
    case '/':
      return right === 0 ? new Bad('#DIV/0!') : finite(left / right);
    default:
      return finite(left ** right);
  }
}

/** A formula after `move` gave each row its new number, or null for the row that is gone. */
function moved(text, move, gone) {
  if (!text.startsWith('=') || !parse(text)) return text;
  const parts = split(text);
  let out = '';
  let done = 0;
  const put = (from, to, by) => {
    out += text.slice(done, from) + by;
    done = to;
  };
  for (let i = 0; i < parts.length; i++) {
    const part = parts[i];
    if (part.kind !== 'cell') continue;
    if (parts[i + 1]?.raw === ':') {
      const other = parts[i + 2];
      const rows = [row(part.raw), row(other.raw)];
      if (rows[0] === gone && rows[1] === gone) put(part.start, other.end, '#REF!');
      else {
        // a corner that is gone moves into the range
        const inward = (mine, its) => (mine === gone ? move(mine + (its > mine ? 1 : -1)) : move(mine));
        put(part.start, part.end, part.raw[0] + inward(rows[0], rows[1]));
        put(other.start, other.end, other.raw[0] + inward(rows[1], rows[0]));
      }
      i += 2;
    } else if (row(part.raw) === gone) put(part.start, part.end, '#REF!');
    else put(part.start, part.end, part.raw[0] + move(row(part.raw)));
  }
  return out + text.slice(done);
}

class Sheet {
  constructor() {
    this.cells = new Map();
    this.past = [];
    this.values = new Map();
  }

  set(cell, text) {
    const old = this.text(cell);
    this.past.push(() => this.put(cell, old));
    this.put(cell, text);
  }

  put(cell, text) {
    if (text === '') this.cells.delete(cell);
    else this.cells.set(cell, text);
    this.values.clear();
  }

  text(cell) {
    return this.cells.get(cell) ?? '';
  }

  insertRow(n) {
    this.move((r) => (r >= n ? r + 1 : r));
  }

  deleteRow(n) {
    this.move((r) => (r > n ? r - 1 : r), n);
  }

  move(to, gone) {
    const old = this.cells;
    this.past.push(() => {
      this.cells = old;
      this.values.clear();
    });
    this.cells = new Map();
    for (const [cell, text] of old) {
      if (row(cell) !== gone) this.cells.set(cell[0] + to(row(cell)), moved(text, to, gone));
    }
    this.values.clear();
  }

  undo() {
    const back = this.past.pop();
    back?.();
    return back !== undefined;
  }

  get(cell) {
    const value = this.value(cell);
    if (value instanceof Bad) return value.name;
    return value ?? '';
  }

  /** The cells there are in a range, row by row. */
  within({ top, bottom, first, last }) {
    const found = [];
    for (const cell of this.cells.keys()) {
      const column = cell.charCodeAt(0);
      if (row(cell) >= top && row(cell) <= bottom && column >= first && column <= last) found.push(cell);
    }
    return found.sort((a, b) => row(a) - row(b) || a.charCodeAt(0) - b.charCodeAt(0));
  }

  /** Without calling itself: cells may need one another thousands deep. */
  value(wanted) {
    const open = [];
    const inWork = new Set();
    const begin = (cell) => {
      const text = this.cells.get(cell);
      if (text === undefined) return this.values.set(cell, null);
      if (!text.startsWith('=')) {
        return this.values.set(cell, /^-?\d+(\.\d+)?$/.test(text) ? Number(text) : text);
      }
      const tree = parse(text);
      if (!tree) return this.values.set(cell, new Bad('#ERROR!'));
      inWork.add(cell);
      open.push({ cell, steps: work(tree), send: undefined });
    };
    if (!this.values.has(wanted)) begin(wanted);
    while (open.length > 0) {
      const top = open.at(-1);
      const { done, value } = top.steps.next(top.send);
      if (done) {
        this.values.set(top.cell, value ?? 0);
        inWork.delete(top.cell);
        open.pop();
        if (open.length > 0) open.at(-1).send = this.values.get(top.cell);
      } else if (typeof value === 'object') top.send = this.within(value);
      else if (inWork.has(value)) {
        // all that are open need this one
        for (const { cell } of open) this.values.set(cell, new Bad('#CYCLE!'));
        open.length = 0;
      } else {
        if (!this.values.has(value)) begin(value);
        if (open.at(-1) === top) top.send = this.values.get(value);
      }
    }
    return this.values.get(wanted);
  }
}

module.exports = { Sheet };
