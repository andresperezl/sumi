// `svg.ticks`, `svg.slice` and `svg.spread`: the arithmetic of charts. They draw nothing.
const chartFail = (name, m) => { throw new Error(`svg.${name}: ${m}`); };
const shown = (v) => (typeof v === 'string' ? `the text '${v}'` : Array.isArray(v) ? 'a list' : v === null || typeof v !== 'object' ? String(v) : 'an object');
function chartNumber(name, what, v) {
  if (typeof v !== 'number' || !Number.isFinite(v)) chartFail(name, `${what} must be a finite number, not ${shown(v)}`);
  return v;
}
function chartOptions(name, o, known) {
  if (!o || typeof o !== 'object' || Array.isArray(o)) chartFail(name, `the options are an object with ${known.join(', ')}`);
  for (const k of Object.keys(o)) if (!known.includes(k)) chartFail(name, `unknown '${k}'; it takes ${known.join(', ')}`);
  return Object.fromEntries(Object.entries(o).filter(([, v]) => v !== undefined));
}

// A tick is a whole number `n` of units 10^exp, so neither its value nor its label carries the error of a sum.
const tickValue = (n, exp) => Number(`${n}e${exp}`);
function tickLabel(n, exp, o) {
  const digits = n ? String(Math.abs(n)) + '0'.repeat(Math.max(exp, 0)) : '0', cut = Math.max(-exp, 0), all = digits.padStart(cut + 1, '0');
  const whole = all.slice(0, all.length - cut).replace(/\B(?=(\d{3})+$)/g, () => o.thousands);
  return (n < 0 ? '\u2212' : '') + whole + (cut ? o.decimal + all.slice(-cut) : '') + o.unit;
}
function ticks(min, max, options) {
  const fail = (m) => chartFail('ticks', m);
  const o = { count: 5, decimal: '.', thousands: '', unit: '', ...chartOptions('ticks', options === undefined ? {} : options, ['count', 'decimal', 'thousands', 'unit']) };
  chartNumber('ticks', 'min', min);
  chartNumber('ticks', 'max', max);
  if (min === max) fail(`min and max are both ${min}, which gives no axis; start it at 0, and if every value is 0, end it at 1`);
  if (min > max) fail(`min (${min}) is above max (${max})`);
  if (!Number.isInteger(o.count) || o.count < 2 || o.count > 100) fail(`count must be a whole number from 2 to 100, not ${shown(o.count)}`);
  for (const k of ['decimal', 'thousands', 'unit']) if (typeof o[k] !== 'string') fail(`${k} must be a string, not ${shown(o[k])}`);
  if (!o.decimal || /[\d-]/.test(o.decimal + o.thousands) || o.decimal === o.thousands) fail('decimal and thousands must be two different signs, and no digits');
  if (/^\d/.test(o.unit)) fail(`unit must not begin with a digit: '${o.unit}' would read as part of the number`);
  const span = max - min, far = Math.max(-min, max);
  if (far > 1e21 || span < 1e-21) fail('the numbers are too large or too small to label; scale them first and say so in unit');
  if (span / far < 1e-12) fail(`${min} and ${max} are too close together for their size`);
  for (let exp = Math.floor(Math.log10(span / o.count)) - 1; ; exp++) {
    // Steps of 25, 250, ... are round; 2.5 would only add a decimal.
    for (const [m, e] of [[1, exp], [2, exp], ...(exp > 0 ? [[25, exp - 1]] : []), [5, exp]]) {
      const at = (k) => tickValue(k * m, e);
      let lo = Math.floor(min / at(1)), hi = Math.ceil(max / at(1));
      // The division may be off by one step either way.
      while (at(lo) > min) lo--;
      while (at(lo + 1) <= min) lo++;
      while (at(hi) < max) hi++;
      while (at(hi - 1) >= max) hi--;
      if (hi - lo <= o.count) return Array.from({ length: hi - lo + 1 }, (_, i) => ({ value: at(lo + i), label: tickLabel((lo + i) * m, e, o) }));
    }
  }
}

function slice(options) {
  const fail = (m) => chartFail('slice', m);
  const o = { cx: 0, cy: 0, inner: 0, ...chartOptions('slice', options, ['cx', 'cy', 'r', 'inner', 'from', 'to']) };
  for (const k of ['cx', 'cy', 'r', 'inner', 'from', 'to']) chartNumber('slice', k, o[k]);
  if (o.r <= 0) fail(`r must be above 0, not ${o.r}`);
  if (o.inner < 0 || o.inner >= o.r) fail(`inner must be from 0 to less than r (${o.r}), not ${o.inner}`);
  const turn = o.to - o.from;
  if (turn < 0) fail(`to (${o.to}) is before from (${o.from}); a negative value has no place in a pie`);
  if (turn > 360 + 1e-9) fail(`from ${o.from} to ${o.to} is more than a full circle; the angles are degrees`);
  if (!turn) return '';
  const full = turn > 360 - 1e-9, parts = Math.ceil(turn / 120);
  const point = (r, i) => {
    const a = (o.from + turn * i / parts) * Math.PI / 180;
    return `${+(o.cx + r * Math.sin(a)).toFixed(6)} ${+(o.cy - r * Math.cos(a)).toFixed(6)}`;
  };
  // Arcs of 120 degrees at most: SVG draws none between two equal points, as in a full circle.
  const arcs = (r, back) => Array.from({ length: parts }, (_, i) => `A${r} ${r} 0 0 ${back ? 0 : 1} ${point(r, back ? parts - 1 - i : i + 1)}`).join('');
  const outer = `M${point(o.r, 0)}${arcs(o.r)}`;
  if (!o.inner) return full ? `${outer}Z` : `${outer}L${+o.cx.toFixed(6)} ${+o.cy.toFixed(6)}Z`;
  return `${outer}${full ? 'ZM' : 'L'}${point(o.inner, parts)}${arcs(o.inner, true)}Z`;
}

function spread(labels, options) {
  const fail = (m) => chartFail('spread', m);
  const o = { gap: 0, min: -Infinity, max: Infinity, ...chartOptions('spread', options === undefined ? {} : options, ['gap', 'min', 'max']) };
  for (const k of ['gap', 'min', 'max']) if (options && options[k] !== undefined) chartNumber('spread', k, o[k]);
  if (!Array.isArray(labels)) fail(`the labels are a list of {at, size}, not ${shown(labels)}`);
  const list = labels.map((l, i) => {
    const { at, size } = chartOptions('spread', l, ['at', 'size']);
    chartNumber('spread', `at of label ${i + 1}`, at);
    if (chartNumber('spread', `size of label ${i + 1}`, size) < 0) fail(`size of label ${i + 1} is negative`);
    return { at, size, i };
  }).sort((a, b) => a.at - b.at || a.i - b.i);
  if (o.gap < 0) fail(`gap must not be negative, it is ${o.gap}`);
  const need = list.reduce((s, l) => s + l.size, o.gap * Math.max(list.length - 1, 0));
  if (need > o.max - o.min + 1e-9) fail(`${list.length} labels need ${+need.toFixed(3)}, but from min to max there is ${+(o.max - o.min).toFixed(3)}: use smaller type, fewer labels or more room`);
  // Side by side from 0, each label wants to shift by `at` less its place; neighbours that would cross share their mean shift.
  const groups = [];
  let edge = 0;
  for (const l of list) {
    l.place = edge + l.size / 2;
    edge += l.size + o.gap;
    let g = { sum: l.at - l.place, of: [l] };
    while (groups.length && groups[groups.length - 1].sum / groups[groups.length - 1].of.length >= g.sum / g.of.length) {
      const before = groups.pop();
      g = { sum: before.sum + g.sum, of: before.of.concat(g.of) };
    }
    groups.push(g);
  }
  const out = [];
  for (const g of groups) for (const l of g.of) out[l.i] = +(l.place + Math.max(o.min, Math.min(o.max - need, g.sum / g.of.length))).toFixed(6);
  return out;
}
