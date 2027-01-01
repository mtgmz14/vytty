'use strict';
// A local console on Windows (ConPTY) has a screen of its own, without the
// history. When its size changes it wraps the lines on that screen anew and
// draws all of it again, from the first row. The terminal wraps its lines too,
// history included, so both screens have to start at the same text: otherwise
// lines are drawn over, or are there twice.
// xterm.js has no public way to say where the screen starts; `b` is its buffer
// (common/buffer/Buffer.ts: `ybase` is the first row of the screen).
window.VyttyConPty = (() => {
  const bufferOf = (term) => term._core._bufferService.buffers.normal;

  // The screen starts at row `top`, and the cursor is in row `cursor`.
  function setTop(term, b, top, cursor) {
    const atEnd = b.ydisp === b.ybase;
    while (b.lines.length > top + term.rows) b.lines.pop();
    while (b.lines.length < top + term.rows) {
      if (b.lines.length === b.lines.maxLength) { top--; cursor--; } // the oldest line goes
      b.lines.push(b.getBlankLine());
    }
    b.ybase = top;
    b.ydisp = atEnd ? top : Math.min(b.ydisp, top);
    b.y = Math.max(0, Math.min(term.rows - 1, cursor - top));
    term.refresh(0, term.rows - 1);
  }

  // The console starts below what is in the terminal already, which it does
  // not know: that goes into the history.
  function start(term) {
    const b = bufferOf(term);
    setTop(term, b, b.ybase + b.y, b.ybase + b.y);
  }

  const wrapped = (b, i) => i < b.lines.length && b.lines.get(i).isWrapped;
  // The row where the line of row `i` starts, or the n-th one from there up.
  function startOf(b, i, n = 1) {
    for (; i > 0; i--) if (!wrapped(b, i) && --n === 0) break;
    return Math.max(0, i);
  }
  // How many lines start below row `from`, down to row `to`.
  function count(b, from, to) {
    let n = 0;
    for (let i = from + 1; i <= to; i++) if (!wrapped(b, i)) n++;
    return n;
  }
  function lastText(b) {
    let i = b.lines.length - 1;
    while (i >= 0 && !b.lines.get(i).getTrimmedLength()) i--;
    return i;
  }

  // `apply` gives the terminal its new size. Places are found again by counting
  // lines up from the last text: a full history loses lines at its start, and
  // the markers of xterm.js are wrong then.
  function resize(term, cols, apply) {
    const b = bufferOf(term);
    const old = term.cols;
    const from = b.ybase;
    // The console knows only the end of a line that starts in the history.
    if (cols !== old) b.lines.get(from).isWrapped = false;
    const text = lastText(b);
    const row = Math.max(from, startOf(b, from + b.y));
    const offset = (from + b.y - row) * old + Math.min(b.x, old - 1);
    const lines = count(b, from, text); // below the first row of the screen
    const below = count(b, from, row) - (text < from ? 0 : lines); // from the last text to the cursor

    apply();
    const end = lastText(b);
    let top = b.ybase;
    if (text >= from) top = cols === old ? Math.max(0, end - (text - from)) : startOf(b, end, lines + 1);
    let cursor = text < from ? top : startOf(b, end, Math.max(1, 1 - below));
    for (let n = below; n > 0;) if (!wrapped(b, ++cursor)) n--;
    cursor += Math.floor(offset / term.cols);
    // What does not fit leaves the screen at the top.
    setTop(term, b, Math.max(top, Math.max(end, cursor) - term.rows + 1), cursor);
  }

  return { start, resize };
})();
