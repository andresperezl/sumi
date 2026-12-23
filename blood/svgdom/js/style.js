// el.style and el.classList, written onto the style and class attributes the way sumi 0.4.1 (linkedom) writes them.
(function () {
const TEXTS = globalThis.__svgdomTexts;
class SumiError extends Error {
  constructor(m) { super(m); this.name = 'SumiError'; }
}
const fill = (s, vars) => s.replace(/\{(\w+)\}/g, (m, k) => vars[k]);
const kebab = (n) => String(n).replace(/(([A-Z0-9])([A-Z0-9][a-z]))|(([a-z0-9]+)([A-Z]))/g, '$2$5-$3$6').toLowerCase();
const camel = (k) => k.replace(/-([a-z])/g, (m, c) => c.toUpperCase());

// The style properties SVG documents use (presentation attributes, text and font properties, SVG 2 geometry).
const PROPS = [
  'alignment-baseline', 'baseline-shift', 'clip', 'clip-path', 'clip-rule', 'color', 'color-interpolation',
  'color-interpolation-filters', 'color-profile', 'color-rendering', 'cursor', 'direction', 'display', 'dominant-baseline',
  'enable-background', 'fill', 'fill-opacity', 'fill-rule', 'filter', 'flood-color', 'flood-opacity', 'font', 'font-family',
  'font-feature-settings', 'font-kerning', 'font-size', 'font-size-adjust', 'font-stretch', 'font-style', 'font-variant',
  'font-variant-caps', 'font-variant-east-asian', 'font-variant-ligatures', 'font-variant-numeric', 'font-variation-settings',
  'font-weight', 'glyph-orientation-horizontal', 'glyph-orientation-vertical', 'image-rendering', 'inline-size', 'isolation',
  'kerning', 'letter-spacing', 'lighting-color', 'line-height', 'marker', 'marker-end', 'marker-mid', 'marker-start', 'mask',
  'mask-type', 'mix-blend-mode', 'opacity', 'overflow', 'paint-order', 'pointer-events', 'shape-inside', 'shape-margin',
  'shape-padding', 'shape-rendering', 'shape-subtract', 'solid-color', 'solid-opacity', 'stop-color', 'stop-opacity', 'stroke',
  'stroke-dasharray', 'stroke-dashoffset', 'stroke-linecap', 'stroke-linejoin', 'stroke-miterlimit', 'stroke-opacity',
  'stroke-width', 'text-align', 'text-anchor', 'text-decoration', 'text-decoration-color', 'text-decoration-line',
  'text-decoration-style', 'text-indent', 'text-orientation', 'text-rendering', 'text-transform', 'transform', 'transform-box',
  'transform-origin', 'unicode-bidi', 'vector-effect', 'visibility', 'white-space', 'word-spacing', 'writing-mode',
  'background-color', 'cx', 'cy', 'r', 'rx', 'ry', 'x', 'y', 'width', 'height', 'd',
];
const parse = (text) => {
  const m = new Map();
  for (const part of text.split(/\s*;\s*/)) {
    const bits = part.split(':');
    if (bits.length < 2) continue;
    const k = bits[0].trim(), v = bits.slice(1).join(':').trim();
    if (k && v) m.set(k, v);
  }
  return m;
};
const write = (m) => { const out = []; m.forEach((v, k) => out.push(k + ':' + v)); return out.join(';'); };

// Values a script set keep their type (a number reads back as a number) until the attribute is changed some other way.
const STATE = new Map(); // element handle -> {text, map}
class CSSStyle {
  constructor(el) { Object.defineProperty(this, '_el', { value: el }); }
  _map() {
    const cur = this._el.getAttribute('style');
    let st = STATE.get(this._el);
    if (st === undefined || st.text !== cur) { st = { text: cur, map: cur === null ? new Map() : parse(cur) }; STATE.set(this._el, st); }
    return st;
  }
  _get(name) { const v = this._map().map.get(kebab(name)); return v === undefined ? '' : v; }
  _set(name, v) {
    const st = this._map();
    if (v === null || v === undefined) st.map.delete(kebab(name)); else st.map.set(kebab(name), v);
    st.text = write(st.map);
    this._el.setAttribute('style', st.text);
  }
  getPropertyValue(name) { return this._get(name); }
  setProperty(name, value) { this._set(name, value); }
  removeProperty(name) { this._set(name, null); }
  get cssText() { return write(this._map().map); }
  set cssText(v) { this._el.setAttribute('style', String(v)); }
  get length() { return this._map().map.size; }
  item(i) { const k = [...this._map().map.keys()][i]; return k === undefined ? '' : k; }
  [Symbol.iterator]() { return [...this._map().map.keys()][Symbol.iterator](); }
  toString() { return this.cssText; }
}
for (const k of PROPS) {
  for (const name of k.indexOf('-') < 0 ? [k] : [camel(k), k]) {
    Object.defineProperty(CSSStyle.prototype, name, {
      get() { return this._get(k); },
      set(v) { this._set(k, v); },
      configurable: true,
    });
  }
}
const STYLES = new Map(); // element handle -> CSSStyle
const styleOf = (el) => { let s = STYLES.get(el); if (s === undefined) { s = new CSSStyle(el); STYLES.set(el, s); } return s; };
// An unknown name assigned on a style object lands on the object itself; the run fails at its end, naming setProperty.
function checkStyles() {
  STYLES.forEach((s) => {
    for (const k of Object.keys(s)) throw new SumiError(fill(TEXTS.style_unknown, { member: k, kebab: kebab(k) }));
  });
}

class TokenList {
  constructor(el) { Object.defineProperty(this, '_el', { value: el }); }
  _tokens() {
    const c = this._el.getAttribute('class');
    const out = [];
    if (c) for (const t of c.split(/\s+/)) if (t && out.indexOf(t) < 0) out.push(t);
    return out;
  }
  _write(ts) { this._el.setAttribute('class', ts.join(' ')); }
  get length() { return this._tokens().length; }
  get size() { return this.length; }
  get value() { return this._tokens().join(' '); }
  item(i) { const t = this._tokens()[i]; return t === undefined ? null : t; }
  contains(t) { return this._tokens().indexOf(t) >= 0; }
  has(t) { return this.contains(t); }
  add(...ts) { const cur = this._tokens(); for (const t of ts) if (t && cur.indexOf(t) < 0) cur.push(t); this._write(cur); }
  remove(...ts) { this._write(this._tokens().filter((t) => ts.indexOf(t) < 0)); }
  toggle(...args) {
    const t = args[0], force = args[1];
    const cur = this._tokens();
    if (cur.indexOf(t) >= 0) {
      if (force) return true;
      this._write(cur.filter((x) => x !== t));
      return false;
    }
    if (force || args.length === 1) { cur.push(t); this._write(cur); return true; }
    return false;
  }
  replace(a, b) {
    const cur = this._tokens();
    const i = cur.indexOf(a);
    if (i < 0) return false;
    cur.splice(i, 1);
    if (cur.indexOf(b) < 0) cur.push(b);
    this._write(cur);
    return true;
  }
  supports() { return true; }
  forEach(f, self) { const ts = this._tokens(); for (const t of ts) f.call(self, t, t, this); }
  keys() { return this._tokens()[Symbol.iterator](); }
  values() { return this._tokens()[Symbol.iterator](); }
  entries() { return this._tokens().map((t) => [t, t])[Symbol.iterator](); }
  [Symbol.iterator]() { return this._tokens()[Symbol.iterator](); }
  toString() { return this.value; }
}

Object.defineProperty(globalThis, '__svgdomStyle', { value: { styleOf, TokenList, checkStyles, SumiError, fill, kebab } });
})();
