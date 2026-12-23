// CSS selectors over DOM handles: compile(selector) gives a test (element, scope) -> bool.
(function () {
const ELEMENT = 1, DOCUMENT = 9;
class SyntaxErr extends Error {
  constructor(m) { super(m); this.name = 'SyntaxError'; }
}
// type, *, #id, .class, [attr], [attr op "v"] (= ~= |= ^= $= *=), ns\:names, descendant, >, +, ~, comma,
// :not(), :first-child, :last-child, :only-child, :nth-child(an+b), :first-of-type, :last-of-type, :root, :empty
const selCache = new Map();
function compile(sel) {
  const key = String(sel);
  let m = selCache.get(key);
  if (m === undefined) { m = parseSelector(key); selCache.set(key, m); }
  return m;
}
function parseSelector(src) {
  let i = 0;
  const bad = () => { throw new SyntaxErr("'" + src + "' is not a valid selector"); };
  const ws = () => { while (i < src.length && /\s/.test(src[i])) i++; };
  const ident = () => {
    let s = '';
    while (i < src.length) {
      const ch = src[i];
      if (ch === '\\' && i + 1 < src.length) { s += src[i + 1]; i += 2; continue; }
      if (/[-\w\u00a0-\uffff]/.test(ch)) { s += ch; i++; continue; }
      break;
    }
    return s;
  };
  const value = () => {
    const q = src[i];
    if (q === '"' || q === "'") {
      const e = src.indexOf(q, i + 1);
      if (e < 0) bad();
      const v = src.slice(i + 1, e).replace(/\\(.)/g, '$1');
      i = e + 1;
      return v;
    }
    const v = ident();
    if (!v) bad();
    return v;
  };
  const compound = () => {
    const tests = [];
    if (src[i] === '*') { i++; } else if (i < src.length && /[-\w\\\u00a0-\uffff]/.test(src[i])) {
      const t = ident();
      tests.push((e) => e.localName === t);
    }
    for (;;) {
      const ch = src[i];
      if (ch === '#') { i++; const v = ident(); if (!v) bad(); tests.push((e) => e.getAttribute('id') === v); }
      else if (ch === '.') { i++; const v = ident(); if (!v) bad(); tests.push((e) => { const c = e.getAttribute('class'); return c !== null && (' ' + c.replace(/\s+/g, ' ') + ' ').indexOf(' ' + v + ' ') >= 0; }); }
      else if (ch === '[') {
        i++; ws();
        const name = ident(); if (!name) bad(); ws();
        let op = '';
        if (src[i] === ']') { i++; tests.push((e) => e.hasAttribute(name)); continue; }
        if (src[i] === '=') { op = '='; i++; } else if ('~|^$*'.indexOf(src[i]) >= 0 && src[i + 1] === '=') { op = src[i] + '='; i += 2; } else bad();
        ws(); const v = value(); ws();
        if (src[i] === 'i' || src[i] === 's') { i++; ws(); }
        if (src[i] !== ']') bad();
        i++;
        tests.push((e) => {
          const a = e.getAttribute(name);
          if (a === null) return false;
          switch (op) {
            case '=': return a === v;
            case '~=': return a.split(/\s+/).indexOf(v) >= 0;
            case '|=': return a === v || a.startsWith(v + '-');
            case '^=': return v !== '' && a.startsWith(v);
            case '$=': return v !== '' && a.endsWith(v);
            default: return v !== '' && a.indexOf(v) >= 0;
          }
        });
      } else if (ch === ':') {
        i++;
        const name = ident().toLowerCase();
        let arg = null;
        if (src[i] === '(') {
          let depth = 1, j = i + 1;
          for (; j < src.length && depth; j++) { if (src[j] === '(') depth++; else if (src[j] === ')') depth--; }
          if (depth) bad();
          arg = src.slice(i + 1, j - 1).trim();
          i = j;
        }
        tests.push(pseudo(name, arg, bad));
      } else break;
    }
    return tests;
  };
  const list = [];
  for (;;) {
    ws();
    const steps = []; // [combinator, tests]
    let comb = ' ';
    for (;;) {
      const tests = compound();
      if (!tests.length && !(src[i - 1] === '*')) bad();
      steps.push([comb, tests]);
      const before = i;
      ws();
      if (i >= src.length || src[i] === ',') break;
      if ('>+~'.indexOf(src[i]) >= 0) { comb = src[i]; i++; ws(); }
      else if (i > before) comb = ' ';
      else bad();
    }
    list.push(steps);
    if (src[i] === ',') { i++; continue; }
    break;
  }
  if (i < src.length) bad();
  const ok = (e, tests) => { for (const t of tests) if (!t(e)) return false; return true; };
  const match = (e, steps, k, scope) => {
    if (!ok(e, steps[k][1])) return false;
    if (k === 0) return true;
    const comb = steps[k][0];
    if (comb === '>') { const p = e.parentNode; return !!p && p !== scope && p.nodeType === ELEMENT && match(p, steps, k - 1, scope); }
    if (comb === ' ') { for (let p = e.parentNode; p && p !== scope && p.nodeType === ELEMENT; p = p.parentNode) if (match(p, steps, k - 1, scope)) return true; return false; }
    if (comb === '+') { const s = e.previousElementSibling; return !!s && match(s, steps, k - 1, scope); }
    for (let s = e.previousElementSibling; s; s = s.previousElementSibling) if (match(s, steps, k - 1, scope)) return true;
    return false;
  };
  return (e, scope) => {
    for (const steps of list) if (match(e, steps, steps.length - 1, scope)) return true;
    return false;
  };
}
function nth(arg, bad) {
  const a = arg.replace(/\s+/g, '').toLowerCase();
  if (a === 'odd') return [2, 1];
  if (a === 'even') return [2, 0];
  const m = /^([+-]?\d*)n([+-]\d+)?$/.exec(a);
  if (m) return [m[1] === '' || m[1] === '+' ? 1 : m[1] === '-' ? -1 : parseInt(m[1], 10), m[2] ? parseInt(m[2], 10) : 0];
  if (/^[+-]?\d+$/.test(a)) return [0, parseInt(a, 10)];
  bad();
}
function pseudo(name, arg, bad) {
  const idx = (e, sameType) => { let i = 1; for (let s = e.previousElementSibling; s; s = s.previousElementSibling) if (!sameType || s.localName === e.localName) i++; return i; };
  const fits = (ab, i) => (ab[0] === 0 ? i === ab[1] : (i - ab[1]) / ab[0] >= 0 && (i - ab[1]) % ab[0] === 0);
  switch (name) {
    case 'first-child': return (e) => !e.previousElementSibling;
    case 'last-child': return (e) => !e.nextElementSibling;
    case 'only-child': return (e) => !e.previousElementSibling && !e.nextElementSibling;
    case 'first-of-type': return (e) => idx(e, true) === 1;
    case 'last-of-type': return (e) => { for (let s = e.nextElementSibling; s; s = s.nextElementSibling) if (s.localName === e.localName) return false; return true; };
    case 'nth-child': { const ab = nth(arg || '', bad); return (e) => fits(ab, idx(e, false)); }
    case 'nth-of-type': { const ab = nth(arg || '', bad); return (e) => fits(ab, idx(e, true)); }
    case 'root': return (e) => e.parentNode && e.parentNode.nodeType === DOCUMENT;
    case 'empty': return (e) => e._kids.length === 0;
    case 'not': { const m = compile(arg || ''); return (e) => !m(e, null); }
    case 'is': case 'where': { const m = compile(arg || ''); return (e) => m(e, null); }
    case 'has': { const s = arg || ''; compile(s); return (e) => e.querySelector(s) !== null; }
    default: bad();
  }
}
Object.defineProperty(globalThis, '__compile', { value: compile, enumerable: false });
})();
