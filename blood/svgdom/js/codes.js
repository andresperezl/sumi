// `svg.barcode` and `svg.qr`. An encoder turns the value into whole modules; `draw` does the rest for every kind.
const L = '0001101 0011001 0010011 0111101 0100011 0110001 0101111 0111011 0110111 0001011'.split(' ');
const R = L.map((c) => c.replace(/./g, (b) => 1 - b)), G = R.map((c) => c.split('').reverse().join(''));
const FIRST = 'LLLLLL LLGLGG LLGGLG LLGGGL LGLLGG LGGLLG LGGGLL LGLGLG LGLGGL LGGLGL'.split(' ');
const MM = 0.33, GUARD = 5, BELOW = 9.33, DIGIT = 7.6;
// digits, quiet zone left and right in modules, height of the bars in mm, bars that reach down, middles of the digits
const cells = (from, n) => Array.from({ length: n }, (_, i) => from + 3.5 + 7 * i);
const EAN = {
  ean13: { n: 13, quiet: [11, 7], height: 22.85, long: [[0, 3], [45, 50], [92, 95]], at: [-6, ...cells(3, 6), ...cells(50, 6)] },
  upca: { n: 12, quiet: [9, 9], height: 22.85, long: [[0, 10], [45, 50], [85, 95]], at: [-5, ...cells(10, 5), ...cells(50, 5), 100], small: true },
  ean8: { n: 8, quiet: [7, 7], height: 18.23, long: [[0, 3], [31, 36], [64, 67]], at: [...cells(3, 4), ...cells(36, 4)] },
};
let call;
const fail = (m) => { throw new Error(`svg.${call}: ${m}`); };
const checkDigit = (d) => String((10 - d.split('').reverse().reduce((s, c, i) => s + c * (i % 2 ? 1 : 3), 0) % 10) % 10);

function ean(kind, given) {
  const k = EAN[kind], v = given.replace(/[\s-]/g, ''), odd = /[^0-9]/.exec(v), added = v.length === k.n - 1;
  if (odd) fail(`value may only have digits, spaces and hyphens, this has '${odd[0]}'`);
  if (!added && v.length !== k.n) {
    const other = Object.keys(EAN).filter((o) => EAN[o].n === v.length || EAN[o].n === v.length + 1);
    fail(`${kind} takes ${k.n - 1} or ${k.n} digits, this has ${v.length}` + (other.length ? `, which ${other.join(' and ')} would take` : ''));
  }
  const head = v.slice(0, k.n - 1), check = checkDigit(head), value = head + check;
  if (!added && value !== v) fail(`${v} ends in ${v[k.n - 1]}, but its check digit is ${check} (${value}). Check the number, or give only the first ${k.n - 1} digits`);
  const d = (kind === 'upca' ? '0' : '') + value, half = kind === 'ean8' ? 4 : 7;
  const left = kind === 'ean8' ? d.slice(0, 4).split('').map((c) => L[c]) : d.slice(1, 7).split('').map((c, i) => (FIRST[d[0]][i] === 'L' ? L : G)[c]);
  const bits = '101' + left.join('') + '01010' + d.slice(half).split('').map((c) => R[c]).join('') + '101', bars = [];
  bits.replace(/1+/g, (run, x) => { bars.push([x, run.length, k.long.some(([a, b]) => x >= a && x < b)]); });
  const out = { value, check_digit: added ? 'added' : 'checked', width: k.quiet[0] + bits.length + k.quiet[1], left: k.quiet[0], height: k.height, bars, at: k.at, parts: k.small ? [[0, 1], [1, 11], [11, 12]] : [[0, k.n]], notes: [] };
  if (kind === 'ean13' && added && checkDigit(v.slice(0, 11)) === v[11]) out.notes.push('If this is a complete UPC-A, use kind upca.');
  return out;
}

// Code 128: the widths of the bars and gaps of symbols 0 to 105; the stop has one bar more.
const WIDTHS = ('212222 222122 222221 121223 121322 131222 122213 122312 132212 221213 221312 231212 112232 122132 122231 113222 123122 123221 223211 221132 221231 '
  + '213212 223112 312131 311222 321122 321221 312212 322112 322211 212123 212321 232121 111323 131123 131321 112313 132113 132311 211313 231113 231311 112133 '
  + '112331 132131 113123 113321 133121 313121 211331 231131 213113 213311 213131 311123 311321 331121 312113 312311 332111 314111 221411 431111 111224 111422 '
  + '121124 121421 141122 141221 112214 112412 122114 122411 142112 142211 241211 221114 413111 241112 134111 111242 121142 121241 114212 124112 124211 411212 '
  + '421112 421211 212141 214121 412121 111143 111341 131141 114113 114311 411113 411311 113141 114131 311141 411131 211412 211214 211232 2331112').split(' ');
const SHIFT = 98, SWITCH = { A: 101, B: 100, C: 99 }, START = { A: 103, B: 104, C: 105 }, STOP = 106;

function code128(value) {
  const odd = /[^\x00-\x7f]/u.exec(value), shorter = (a, b) => !a || b && b.length < a.length ? b : a;
  if (!value) fail('value is empty');
  if (odd) fail(`code128 cannot hold '${odd[0]}', only ASCII characters; svg.qr takes any text`);
  // From the end: the fewest symbols for the rest of the text, when set A, B or C is on. A has control characters, B small letters, C pairs of digits.
  let next = { A: [], B: [], C: [] }, afterNext = {};
  for (let i = value.length - 1; i >= 0; i--) {
    const c = value.charCodeAt(i), inA = c < 32 ? c + 64 : c - 32, pair = /^\d\d/.test(value.slice(i, i + 2)) && afterNext.C;
    const here = { A: [...(c < 96 ? [] : [SHIFT]), inA, ...next.A], B: [...(c > 31 ? [] : [SHIFT]), inA, ...next.B], C: pair && [Number(value.slice(i, i + 2)), ...pair] };
    const best = {};
    for (const on of 'ABC') best[on] = 'ABC'.split('').reduce((a, to) => to === on || !here[to] ? a : shorter(a, [SWITCH[to], ...here[to]]), here[on]);
    [next, afterNext] = [best, next];
  }
  const symbols = ['B', 'A', 'C'].map((on) => [START[on], ...next[on]]).reduce(shorter), bars = [];
  symbols.push(symbols.reduce((sum, symbol, i) => sum + symbol * i) % 103, STOP);
  let x = 0;
  symbols.map((symbol) => WIDTHS[symbol]).join('').split('').forEach((w, i) => { if (i % 2 === 0) bars.push([x, Number(w), false]); x += Number(w); });
  return { value, width: x + 20, left: 10, height: 15, below: 11.5, bars, label: value.replace(/[\x00-\x1f\x7f]/g, ' '), notes: [] };
}

// How many mm a unit of `parent` is when printed.
function unitMm(parent, svg) {
  const css = svg.$$('style').some((s) => /(^|[;{\s])(transform|scale|rotate|zoom)\s*:/.test(s.textContent)), no = (e, why) => fail(`the size in mm cannot be kept in '${e.id || e.localName}': ${why}. Put the code outside it`);
  let k = 1;
  for (let e = parent; e && e.nodeType === 1; e = e.parentNode) {
    if (e !== svg.root && /^(svg|symbol|marker|pattern)$/.test(e.localName)) no(e, `it is a <${e.localName}> with a scale of its own`);
    if (/(^|[;\s])(transform|scale|rotate|zoom)\s*:/.test(e.getAttribute('style') || '') || css && parent !== svg.root) no(e, 'CSS may transform it');
    (e.getAttribute('transform') || '').replace(/(\w+)\s*\(([^)]*)\)/g, (_, name, args) => {
      const [a, b, c, d] = args.trim().split(/[\s,]+/).map(Number), even = (x, y) => Math.abs(x - y) < 1e-6 * Math.abs(a || b);
      if (name === 'scale' && a > 0 && (b === undefined || even(a, b))) k *= a;
      else if (name === 'matrix' && a * d - b * c > 0 && even(a, d) && even(b, -c)) k *= Math.hypot(a, b);
      else if (name !== 'translate' && name !== 'rotate') no(e, 'its transform is skewed, mirrored or not the same in both directions');
    });
  }
  const s = svg.size(), px = ['width', 'height'].map((n) => { const l = svg.length(svg.root.getAttribute(n)); return l && l.px / s[n]; });
  if (px[0] && px[1] && Math.abs(px[0] - px[1]) > 1e-3 * px[0] && svg.root.getAttribute('preserveAspectRatio') === 'none') no(svg.root, 'the page is stretched');
  return k * (px[0] && px[1] ? Math.min(px[0], px[1]) : px[0] || px[1] || 1) * 25.4 / 96;
}

// Error correction words per block and blocks, for versions 1 to 40.
const LEVELS = {
  L: { bits: 1, words: '7 10 15 20 26 18 20 24 30 18 20 24 26 30 22 24 28 30 28 28 28 28 30 30 26 28 30 30 30 30 30 30 30 30 30 30 30 30 30 30',
    blocks: '1 1 1 1 1 2 2 2 2 4 4 4 4 4 6 6 6 6 7 8 8 9 9 10 12 12 12 13 14 15 16 17 18 19 19 20 21 22 24 25' },
  M: { bits: 0, words: '10 16 26 18 24 16 18 22 22 26 30 22 22 24 24 28 28 26 26 26 26 28 28 28 28 28 28 28 28 28 28 28 28 28 28 28 28 28 28 28',
    blocks: '1 1 1 2 2 4 4 4 5 5 5 8 9 9 10 10 11 13 14 16 17 17 18 20 21 23 25 26 28 29 31 33 35 37 38 40 43 45 47 49' },
  Q: { bits: 3, words: '13 22 18 26 18 24 18 22 20 24 28 26 24 20 30 24 28 28 26 30 28 30 30 30 30 28 30 30 30 30 30 30 30 30 30 30 30 30 30 30',
    blocks: '1 1 2 2 4 4 6 6 8 8 8 10 12 16 12 17 16 18 21 20 23 23 25 27 29 34 34 35 38 40 43 45 48 51 53 56 59 62 65 68' },
  H: { bits: 2, words: '17 28 22 16 22 28 26 26 24 28 24 28 22 24 24 30 28 28 26 28 30 24 30 30 30 30 30 30 30 30 30 30 30 30 30 30 30 30 30 30',
    blocks: '1 1 2 4 4 4 5 6 8 8 11 11 16 16 18 16 19 21 25 25 25 34 30 32 35 37 40 42 45 48 51 54 57 60 63 66 70 74 77 81' },
};
const CAPITALS = '0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:';
const MASKS = [(x, y) => (x + y) % 2, (x, y) => y % 2, (x) => x % 3, (x, y) => (x + y) % 3, (x, y) => ((x / 3 | 0) + (y >> 1)) % 2,
  (x, y) => x * y % 2 + x * y % 3, (x, y) => (x * y % 2 + x * y % 3) % 2, (x, y) => ((x + y) % 2 + x * y % 3) % 2];
const words = (level, v) => {
  const [ecc, blocks] = [LEVELS[level].words, LEVELS[level].blocks].map((t) => Number(t.split(' ')[v - 1])), n = (v / 7 | 0) + 2;
  const all = (16 * v + 128) * v + 64 - (v > 1 ? (25 * n - 10) * n - 55 : 0) - (v > 6 ? 36 : 0) >> 3;
  return { ecc, blocks, all, data: all - ecc * blocks };
};

// The text as [value, bits] pairs, in the mode that takes the fewest bits. `size` is how long the length is, by version.
function segment(text) {
  const pairs = (n, f) => (text.match(new RegExp(`.{1,${n}}`, 'g')) || []).map(f);
  if (/^[0-9]+$/.test(text)) return { unit: 'digits', n: text.length, head: [[1, 4]], size: [10, 12, 14], most: (b) => (b / 10 | 0) * 3 + [0, 0, 0, 0, 1, 1, 1, 2, 2, 2][b % 10], data: pairs(3, (t) => [Number(t), [4, 7, 10][t.length - 1]]) };
  if (text.split('').every((c) => CAPITALS.includes(c))) return { unit: 'capitals and digits', n: text.length, head: [[2, 4]], size: [9, 11, 13], most: (b) => (b / 11 | 0) * 2 + (b % 11 > 5 ? 1 : 0), data: pairs(2, (t) => t[1] ? [CAPITALS.indexOf(t[0]) * 45 + CAPITALS.indexOf(t[1]), 11] : [CAPITALS.indexOf(t), 6]) };
  const data = [];
  let hex;
  try { hex = encodeURIComponent(text); } catch { fail('text has half of a surrogate pair, which is no character'); }
  hex.replace(/%(..)|./g, (c, h) => { data.push([h ? parseInt(h, 16) : c.charCodeAt(0), 8]); });
  // Some readers guess the wrong character set unless the ECI mark says UTF-8; a few old ones do not know the mark, so ASCII goes without.
  return { unit: 'bytes', n: data.length, head: data.some(([b]) => b > 127) ? [[7, 4], [26, 8], [4, 4]] : [[4, 4]], size: [8, 16, 16], most: (b) => b >> 3, data };
}

function qrWords(text, level) {
  const s = segment(text), sum = (l) => l.reduce((n, p) => n + p[1], 0), size = (v) => s.size[v < 10 ? 0 : v < 27 ? 1 : 2];
  const room = (l, v) => words(l, v).data * 8 - sum(s.head) - size(v), need = sum(s.data);
  let v = 1;
  while (v <= 40 && room(level, v) < need) v++;
  if (v > 40) {
    const other = ['Q', 'M', 'L'].find((l) => room(l, 40) >= need);
    fail(`this text has ${s.n} ${s.unit}, level ${level} takes at most ${s.most(room(level, 40))}. ` + (other ? `Level ${other} takes ${s.most(room(other, 40))}; or shorten it, or link to it` : 'Shorten it, or link to it'));
  }
  const w = words(level, v), bits = [], put = (value, n) => { while (n--) bits.push(value >> n & 1); };
  for (const [value, n] of [...s.head, [s.n, size(v)], ...s.data]) put(value, n);
  put(0, Math.min(4, w.data * 8 - bits.length));
  put(0, -bits.length & 7);
  for (let pad = 236; bits.length < w.data * 8; pad ^= 236 ^ 17) put(pad, 8);
  const data = Array.from({ length: w.data }, (_, i) => bits.slice(i * 8, i * 8 + 8).reduce((n, b) => n * 2 + b, 0));

  const exp = [1], log = [];
  for (let i = 0; i < 255; i++) { log[exp[i]] = i; exp.push(exp[i] << 1 ^ (exp[i] > 127 ? 285 : 0)); }
  const times = (a, b) => a && b ? exp[(log[a] + log[b]) % 255] : 0;
  let poly = [1];
  for (let i = 0; i < w.ecc; i++) poly = [...poly, 0].map((c, j) => c ^ (j ? times(poly[j - 1], exp[i]) : 0));
  const short = w.blocks - w.data % w.blocks, blocks = [], checks = [];
  for (let b = 0, at = 0; b < w.blocks; b++) {
    const block = data.slice(at, at += (w.data / w.blocks | 0) + (b < short ? 0 : 1)), rest = new Array(w.ecc).fill(0);
    for (const word of block) {
      const f = word ^ rest.shift();
      rest.push(0);
      for (let j = 0; j < w.ecc; j++) rest[j] ^= times(poly[j + 1], f);
    }
    blocks.push(block);
    checks.push(rest);
  }
  const mix = (l) => Array.from({ length: Math.max(...l.map((b) => b.length)) }, (_, i) => l.map((b) => b[i])).flat().filter((x) => x !== undefined);
  return { version: v, words: [...mix(blocks), ...mix(checks)] };
}

// How hard the pattern is to read, by the four rules of the standard.
function penalty(m, n) {
  let score = 0, dark = 0;
  for (let y = 0; y < n; y++) {
    for (const step of [1, n]) {
      let run = 0, last = 0;
      for (let x = 0, i = step === 1 ? y * n : y; x < n; x++, i += step) {
        const p = m[i];
        run = x && p === (last & 1) ? run + 1 : 1;
        if (run >= 5) score += run === 5 ? 3 : 1;
        last = (last << 1 | p) & 2047;
        if (x > 9 && (last === 1488 || last === 93)) score += 40;
        if (step === 1) dark += p;
        if (step === 1 && x && y && p === m[i - 1] && p === m[i - n] && p === m[i - n - 1]) score += 3;
      }
    }
  }
  return score + (Math.abs(dark * 20 - n * n * 10) / (n * n) | 0) * 10;
}

// The dark modules as outlines: rows of rectangles show fine lines between them once the code is rotated.
function outline(m, n) {
  const dark = (x, y) => x >= 0 && y >= 0 && x < n && y < n && m[y * n + x] === 1, top = (x, y) => dark(x, y) && !dark(x, y - 1), done = new Set();
  let d = '';
  for (let i = 0; i < n * n; i++) {
    const left = i % n, first = i / n | 0;
    if (!top(left, first) || top(left - 1, first) || done.has(i)) continue;
    // Around the shape with the dark side on the right, from the left end of a top edge back to it.
    let x = left, y = first, dx = 1, dy = 0;
    d += `M${x + 4} ${y + 4}`;
    do {
      const right = () => dark(x + (dx - dy - 1) / 2, y + (dx + dy - 1) / 2), ahead = () => right() && !dark(x + (dx + dy - 1) / 2, y + (dy - dx - 1) / 2);
      let steps = 0;
      if (dx === 1) done.add(y * n + x);
      while (ahead()) { x += dx; y += dy; steps++; }
      d += (dx ? 'h' : 'v') + steps * (dx + dy);
      [dx, dy] = right() ? [dy, -dx] : [-dy, dx];
    } while (x !== left || y !== first || dx !== 1);
    d += 'z';
  }
  return d;
}

function qrCode(text, level) {
  const { version: v, words: all } = qrWords(text, level), n = 17 + 4 * v, base = new Int8Array(n * n).fill(-1);
  const square = (cx, cy, r, dark) => {
    for (let y = Math.max(0, cy - r); y <= Math.min(n - 1, cy + r); y++) for (let x = Math.max(0, cx - r); x <= Math.min(n - 1, cx + r); x++) base[y * n + x] = dark(Math.max(Math.abs(x - cx), Math.abs(y - cy))) ? 1 : 0;
  };
  for (let i = 0; i < n; i++) base[6 * n + i] = base[i * n + 6] = 1 - i % 2;
  const count = v > 1 ? (v / 7 | 0) + 2 : 0, step = ((v * 8 + count * 3 + 5) / (count * 4 - 4) | 0) * 2, mid = Array.from({ length: count }, (_, i) => i ? n - 7 - (count - 1 - i) * step : 6);
  mid.forEach((x, i) => mid.forEach((y, j) => { if (!(i === 0 && (j === 0 || j === count - 1) || j === 0 && i === count - 1)) square(x, y, 2, (d) => d !== 1); }));
  for (const [x, y] of [[3, 3], [n - 4, 3], [3, n - 4]]) square(x, y, 4, (d) => d < 2 || d === 3);
  const code = (value, n, poly) => { let r = value << n; for (let b = 31; b >= n; b--) if (r >> b & 1) r ^= poly << b - n; return value << n | r; };
  const format = (m, mask) => {
    const f = code(LEVELS[level].bits << 3 | mask, 10, 0x537) ^ 0x5412;
    for (let i = 0; i < 15; i++) {
      const at = i < 6 ? i : i < 8 ? i + 1 : n - 15 + i, to = i < 8 ? n - 1 - i : i === 8 ? 7 : 14 - i;
      m[at * n + 8] = m[8 * n + to] = f >> i & 1;
    }
    m[(n - 8) * n + 8] = 1;
  };
  format(base, 0);
  if (v > 6) for (let i = 0, f = code(v, 12, 0x1f25); i < 18; i++) base[(i / 3 | 0) * n + n - 11 + i % 3] = base[(n - 11 + i % 3) * n + (i / 3 | 0)] = f >> i & 1;

  const free = [];
  for (let right = n - 1, up = true; right > 0; right -= right === 8 ? 3 : 2, up = !up) {
    for (let i = 0; i < n; i++) for (const x of [right, right - 1]) { const at = (up ? n - 1 - i : i) * n + x; if (base[at] < 0) free.push(at); }
  }
  let best = null;
  MASKS.forEach((mask, k) => {
    const m = base.slice();
    free.forEach((at, i) => { m[at] = (all[i >> 3] >> 7 - (i & 7) & 1) ^ (mask(at % n, at / n | 0) ? 0 : 1); });
    format(m, k);
    const score = penalty(m, n);
    if (!best || score < best.score) best = { score, m };
  });
  return { version: v, width: n + 8, height: n + 8, d: outline(best.m, n), notes: [] };
}

// The share of light a colour throws back: of red light for barcodes, which lasers read, and as the eye sees it for QR codes, which cameras read.
function light(name, value, part) {
  const m = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(value);
  if (!m) fail(`${name} must be #rgb or #rrggbb, not '${value}': black is #000, white #fff`);
  return part.reduce((sum, p, i) => {
    const c = parseInt(m[1].length === 3 ? m[1][i] + m[1][i] : m[1].slice(2 * i, 2 * i + 2), 16) / 255;
    return sum + p * (c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4));
  }, 0);
}

const round = (n) => Number(n.toPrecision(7));
function options(svg, name, o, defaults, takes) {
  call = name;
  o = Object.assign({ x: 0, y: 0, fill: '#000', background: '#fff' }, defaults, o);
  const odd = Object.keys(o).find((n) => !takes.includes(n)), wrong = ['x', 'y', 'scale', 'height', 'width'].find((n) => o[n] !== undefined && !(Number.isFinite(o[n]) && (o[n] > 0 || n === 'x' || n === 'y')));
  if (odd) fail(`no option '${odd}'; it takes ${takes.join(', ')}`);
  if (wrong) fail(`${wrong} must be a number` + (wrong === 'x' || wrong === 'y' ? '' : ' above 0'));
  if (o.id && svg.byId(o.id)) fail(`the id '${o.id}' is taken`);
  return o;
}

// `code`: width, height and the path `d` in modules of `mm`; notes; `facts` for the answer. `more` adds parts of its own.
function draw(svg, kind, code, o, { parent, mm, unit, part, seen, why, bars }, more) {
  const back = o.background === 'none' ? null : light('background', o.background, part), dark = light('fill', o.fill, part);
  if (back === null) why.push('sumi does not know what lies behind it without a background');
  else if (back - dark < 0.55) why.push(back < dark ? `the ${bars} are lighter than the background` : `the ${bars} stand out by ${Math.round((back - dark) * 100)} % in ${seen}, less than 55 %`);
  const id = o.id || svg.uid(kind + '-'), g = svg.el('g', { id, transform: `translate(${round(o.x)} ${round(o.y)}) scale(${round(unit)})` }, parent), ids = {};
  const add = (name, tag, attrs, fill, style = '') => { ids[name] = svg.el(tag, { id: `${id}-${name}`, ...attrs, style: `fill:${fill};fill-opacity:1;stroke:none${style}` }, g).id; };
  if (back !== null) add('background', 'rect', { width: code.width, height: round(code.height) }, o.background);
  add(bars, 'path', { d: code.d }, o.fill);
  if (more) more(add, ids);
  if (!['width', 'height'].some((n) => svg.length(svg.root.getAttribute(n)))) code.notes.push('The document has no size, so a unit counts as 1/96 inch: give the <svg> a width and height in mm.');
  if (why.length) svg.warn({ code: 'code_hard_to_read', ids: [id], message: `The ${kind} may be hard to read: ${why.join('; ')}.` });
  const cut = (n) => Number(n.toFixed(2)), size = (k) => ({ width: cut(code.width * k), height: cut(code.height * k) });
  return { id, ids, ...code.facts, size_mm: size(mm), box: { x: o.x, y: o.y, ...size(unit) }, ...(code.notes.length ? { note: code.notes.join(' ') } : {}) };
}

function barcode(svg, o) {
  o = options(svg, 'barcode', o, { scale: 1, digits: true, font: 'monospace' }, ['kind', 'value', 'x', 'y', 'scale', 'height', 'digits', 'font', 'fill', 'background', 'id', 'parent']);
  const long = o.kind === 'code128';
  if (!long && !Object.hasOwn(EAN, o.kind)) fail(`kind is one of ${Object.keys(EAN).join(', ')}, code128, not '${o.kind}'`);
  if (typeof o.value !== 'string') fail('value must be a string: a number loses its leading zeros');
  const code = long ? code128(o.value) : ean(o.kind, o.value), parent = o.parent ? svg.resolve(o.parent) : svg.root, mm = MM * o.scale, tall = (o.height || code.height * o.scale) / mm;
  code.height = tall + (o.digits ? code.below || BELOW : 0);
  code.d = code.bars.map(([x, w, long]) => `M${code.left + x} 0h${w}v${round(tall + (o.digits && long ? GUARD : 0))}h-${w}z`).join('');
  const module_mm = Number(mm.toFixed(3)), why = [];
  if (long && module_mm < 0.25) why.push(`a module is ${module_mm} mm in print, less than 0.25 mm`);
  if (!long && o.scale < 0.8) why.push(`its scale ${o.scale} is below 0.8`);
  code.facts = { kind: o.kind, value: code.value, ...(long ? { module_mm } : { check_digit: code.check_digit }) };
  return draw(svg, o.kind, code, o, { parent, mm, unit: mm / unitMm(parent, svg), part: [1, 0, 0], seen: 'red light', bars: 'bars', why }, o.digits && !/^ +$/.test(code.label) && ((add, ids) => {
    const look = `;font-family:${o.font};font-weight:400;font-style:normal;letter-spacing:0;text-anchor:start`;
    if (long) {
      // In the middle under the bars, as large as the digits of an EAN if it fits between the quiet zones and above the edge.
      const style = look + ';white-space:pre', [digit, text] = svg.measure(['0', code.label], { style: 'font-size:100px' + style });
      const size = Math.min(DIGIT / digit.height, (code.width - 20) / text.width, (code.below - DIGIT - 1.5) / Math.max(0.01, text.y + text.height));
      add('digits', 'text', { x: round(code.width / 2 - (text.x + text.width / 2) * size), y: round(tall + 1 + DIGIT) }, o.fill, `;font-size:${round(size * 100)}px${style}`);
      svg.byId(ids.digits).textContent = code.label;
      return;
    }
    const box = svg.measure(code.value.split(''), { style: 'font-size:100px' + look });
    const size = Math.min(DIGIT / Math.max(...box.map((b) => b.height)), 6 / Math.max(...box.map((b) => b.width)));
    add('digits', 'text', { y: round(tall + 1 + DIGIT) }, o.fill, look);
    for (const [a, b] of code.parts) {
      // With several parts the first and last digit stand outside, smaller.
      const k = b - a === 1 ? size * 0.75 : size, x = box.map((m, i) => round(code.left + code.at[i] - (m.x + m.width / 2) * k)).slice(a, b);
      svg.el('tspan', { x: x.join(' '), style: `font-size:${round(k * 100)}px` }, svg.byId(ids.digits)).textContent = code.value.slice(a, b);
    }
  }));
}

function qr(svg, text, o) {
  o = options(svg, 'qr', o, { level: 'M' }, ['x', 'y', 'width', 'level', 'fill', 'background', 'id', 'parent']);
  if (typeof text !== 'string' || !text) fail('text must be a string that is not empty: svg.qr("https://example.com", {x, y, width})');
  if (!Object.hasOwn(LEVELS, o.level)) fail(`level is one of L, M, Q, H, not '${o.level}'`);
  const parent = o.parent ? svg.resolve(o.parent) : svg.root, per = unitMm(parent, svg), code = qrCode(text, o.level);
  const unit = o.width ? o.width / code.width : 0.5 / per, mm = unit * per, module_mm = Number(mm.toFixed(3));
  code.facts = { version: code.version, level: o.level, module_mm };
  return draw(svg, 'qr', code, o, { parent, mm, unit, part: [0.2126, 0.7152, 0.0722], seen: 'brightness', bars: 'modules', why: module_mm < 0.4 ? [`a module is ${module_mm} mm in print, less than 0.4 mm`] : [] });
}
return { barcode, qr, ticks, slice, spread };
