// `svg.barcode`. A kind turns the value into rectangles in whole modules; `draw` does the rest for every kind.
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
const fail = (m) => { throw new Error('svg.barcode: ' + m); };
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

// The share of red light a colour throws back; scanners often see by red light.
function red(name, value) {
  const m = /^#([0-9a-f])[0-9a-f]{2}$|^#([0-9a-f]{2})[0-9a-f]{4}$/i.exec(value);
  if (!m) fail(`${name} must be #rgb or #rrggbb, not '${value}': black is #000, white #fff`);
  const c = parseInt(m[2] || m[1] + m[1], 16) / 255;
  return c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
}

const TAKES = ['kind', 'value', 'x', 'y', 'scale', 'height', 'digits', 'font', 'fill', 'background', 'id', 'parent'];
function barcode(svg, o) {
  o = Object.assign({ x: 0, y: 0, scale: 1, digits: true, font: 'monospace', fill: '#000', background: '#fff' }, o);
  const odd = Object.keys(o).find((n) => !TAKES.includes(n)), wrong = ['x', 'y', 'scale', 'height'].find((n) => o[n] !== undefined && !(Number.isFinite(o[n]) && (o[n] > 0 || n === 'x' || n === 'y')));
  if (odd) fail(`no option '${odd}'; it takes ${TAKES.join(', ')}`);
  if (!Object.hasOwn(EAN, o.kind)) fail(`kind is one of ${Object.keys(EAN).join(', ')}, not '${o.kind}'`);
  if (typeof o.value !== 'string') fail('value must be a string: a number loses its leading zeros');
  if (wrong) fail(`${wrong} must be a number` + (wrong === 'x' || wrong === 'y' ? '' : ' above 0'));
  if (o.id && svg.byId(o.id)) fail(`the id '${o.id}' is taken`);
  return draw(svg, ean(o.kind, o.value), o);
}
function draw(svg, code, o) {
  const parent = o.parent ? svg.resolve(o.parent) : svg.root, mm = MM * o.scale, unit = mm / unitMm(parent, svg), round = (n) => Number(n.toPrecision(7)), why = [];
  const tall = (o.height || code.height * o.scale) / mm, all = tall + (o.digits ? BELOW : 0), light = o.background === 'none' ? null : red('background', o.background), dark = red('fill', o.fill);
  if (o.scale < 0.8) why.push(`its scale ${o.scale} is below 0.8`);
  if (light === null) why.push('sumi does not know what lies behind it without a background');
  else if (light - dark < 0.55) why.push(light < dark ? 'the bars are lighter than the background' : `the bars stand out by ${Math.round((light - dark) * 100)} % in red light, less than 55 %`);
  const id = o.id || svg.uid(o.kind + '-'), g = svg.el('g', { id, transform: `translate(${round(o.x)} ${round(o.y)}) scale(${round(unit)})` }, parent), ids = {};
  const add = (part, tag, attrs, fill, more = '') => { ids[part] = svg.el(tag, { id: `${id}-${part}`, ...attrs, style: `fill:${fill};fill-opacity:1;stroke:none${more}` }, g).id; };
  if (light !== null) add('background', 'rect', { width: code.width, height: round(all) }, o.background);
  add('bars', 'path', { d: code.bars.map(([x, w, long]) => `M${code.left + x} 0h${w}v${round(tall + (o.digits && long ? GUARD : 0))}h-${w}z`).join('') }, o.fill);
  if (o.digits) {
    const look = `;font-family:${o.font};font-weight:400;font-style:normal;letter-spacing:0;text-anchor:start`;
    const box = svg.measure(code.value.split(''), { style: 'font-size:100px' + look });
    const size = Math.min(DIGIT / Math.max(...box.map((b) => b.height)), 6 / Math.max(...box.map((b) => b.width)));
    add('digits', 'text', { y: round(tall + 1 + DIGIT) }, o.fill, look);
    for (const [a, b] of code.parts) {
      // With several parts the first and last digit stand outside, smaller.
      const k = b - a === 1 ? size * 0.75 : size, x = box.map((m, i) => round(code.left + code.at[i] - (m.x + m.width / 2) * k)).slice(a, b);
      svg.el('tspan', { x: x.join(' '), style: `font-size:${round(k * 100)}px` }, svg.byId(ids.digits)).textContent = code.value.slice(a, b);
    }
  }
  if (!['width', 'height'].some((n) => svg.length(svg.root.getAttribute(n)))) code.notes.push('The document has no size, so a unit counts as 1/96 inch: give the <svg> a width and height in mm.');
  if (why.length) svg.warn({ code: 'code_hard_to_read', ids: [id], message: `The ${o.kind} may be hard to read: ${why.join('; ')}.` });
  const cut = (n) => Number(n.toFixed(2)), out = { id, ids, kind: o.kind, value: code.value, check_digit: code.check_digit, size_mm: { width: cut(code.width * mm), height: cut(all * mm) }, box: { x: o.x, y: o.y, width: cut(code.width * unit), height: cut(all * unit) } };
  return code.notes.length ? Object.assign(out, { note: code.notes.join(' ') }) : out;
}
return barcode;
