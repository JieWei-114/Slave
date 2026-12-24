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
class Sheet {
  set(cell, text) {}

  text(cell) {}

  get(cell) {}

  insertRow(n) {}

  deleteRow(n) {}

  undo() {}
}

module.exports = { Sheet };
