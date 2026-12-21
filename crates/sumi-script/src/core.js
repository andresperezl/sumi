// Evaluated once per QuickJS context as `(function (N, CMDS, PRELUDE) {...})`.
// N: native functions; CMDS: JSON [[name, doc_access 0|1|2]]; PRELUDE: the `svg` helper source.
(function (N, CMDS, PRELUDE) {
  'use strict';
  const G = globalThis;
  const JP = JSON.parse;
  const JS = JSON.stringify;
  const define = Object.defineProperty;
  const names = Object.getOwnPropertyNames;
  const getDesc = Object.getOwnPropertyDescriptor;
  const indirectEval = eval;
  const del = Reflect.deleteProperty;

  class SumiError extends Error {
    constructor(message) {
      super(message);
      define(this, 'name', { value: 'SumiError', writable: true, configurable: true });
    }
  }

  function wrap(e) {
    if (e !== null && typeof e === 'object' && e.__sumi === true) {
      const x = new SumiError(e.message);
      const cause = { code: e.code, message: e.message, retryable: !!e.retryable };
      x.code = e.code;
      x.retryable = !!e.retryable;
      if (e.fix_hint !== undefined) { x.fix_hint = e.fix_hint; cause.fix_hint = e.fix_hint; }
      if (e.details !== undefined) { x.details = e.details; cause.details = e.details; }
      define(x, 'sumi', { value: cause });
      return x;
    }
    return e;
  }

  // ---- SVG DOM cache (Inkscape sessions) ----
  let Parser = null;
  // Marks a Document an inkscape.* command (or a restore) replaced: writes through its nodes
  // would otherwise be lost without a trace.
  const STALE = Symbol('sumi.stale');
  function retire(d) { if (d) d.doc[STALE] = true; }
  function staleCheck(node) {
    const d = node && (node.nodeType === 9 ? node : node.ownerDocument);
    if (d && d[STALE]) {
      const what = node.nodeType === 1 ? '<' + node.localName + (node.getAttribute('id') ? ' id="' + node.getAttribute('id') + '"' : '') + '>' : 'a node';
      throw new SumiError('stale element: ' + what + ' belongs to the document before the last inkscape.* command, ' +
        'which replaced the DOM; writes to it would be lost. Re-find it after the command, e.g. svg.byId(id)');
    }
  }
  // ---- id index behind svg.byId ----
  // id -> its only known holder, or null when there may be several. It may name ids that are gone but
  // never misses one that is present, so every way an id can enter a tree is hooked below.
  let ids = null; // {doc, map}
  function note(el) {
    if (ids === null || !el || el.nodeType !== 1) return;
    const id = el.getAttribute('id');
    if (id === null) return;
    const cur = ids.map.get(id);
    if (cur === undefined) ids.map.set(id, el);
    else if (cur !== el) ids.map.set(id, null);
  }
  function noteTree(node) {
    if (ids === null || !node || (node.nodeType !== 1 && node.nodeType !== 11)) return;
    note(node);
    for (let c = node.firstElementChild; c; c = c.nextElementSibling) noteTree(c);
  }
  function scanIds(d, id) {
    const out = [];
    for (const e of d.querySelectorAll('[id]')) if (id === undefined || e.getAttribute('id') === id) out.push(e);
    return out;
  }
  function attached(d, el) {
    const root = d.documentElement;
    for (let n = el; n; n = n.parentNode) if (n === root) return true;
    return false;
  }
  function findById(d, id) {
    if (ids === null || ids.doc !== d) {
      ids = { doc: d, map: new Map() };
      for (const e of scanIds(d)) note(e);
    }
    const hit = ids.map.get(id);
    if (hit === undefined) return null;
    if (hit !== null) {
      if (hit.getAttribute('id') === id && attached(d, hit)) return hit;
      ids.map.delete(id);
      return null;
    }
    const all = scanIds(d, id);
    if (all.length === 0) ids.map.delete(id);
    else if (all.length === 1) ids.map.set(id, all[0]);
    return all.length ? all[0] : null;
  }

  const MUTATORS = ['appendChild', 'insertBefore', 'removeChild', 'replaceChild', 'replaceChildren', 'append', 'prepend',
    'before', 'after', 'replaceWith', 'remove', 'setAttribute', 'setAttributeNS', 'removeAttribute',
    'removeAttributeNS', 'setAttributeNode', 'setAttributeNodeNS', 'toggleAttribute', 'insertAdjacentElement',
    'insertAdjacentHTML', 'insertAdjacentText', 'normalize'];
  const SETTERS = ['textContent', 'innerHTML', 'outerHTML', 'id', 'className', 'nodeValue', 'data', 'value'];
  const INSERTS = new Set(['appendChild', 'insertBefore', 'replaceChild', 'replaceChildren', 'append', 'prepend',
    'before', 'after', 'replaceWith', 'insertAdjacentElement']);
  const ATTRIBUTE = new Set(['setAttribute', 'setAttributeNS', 'setAttributeNode', 'setAttributeNodeNS', 'toggleAttribute']);
  const guarded = new Map(); // prototype -> wrapped keys
  function guardPrototypes(sample) {
    for (let o = sample; o && o !== Object.prototype; o = Object.getPrototypeOf(o)) {
      let seen = guarded.get(o);
      if (!seen) guarded.set(o, (seen = new Set()));
      for (const k of MUTATORS) {
        const d = getDesc(o, k);
        if (!d || typeof d.value !== 'function' || seen.has(k)) continue;
        seen.add(k);
        const orig = d.value;
        define(o, k, Object.assign({}, d, { value: function (...args) {
          staleCheck(this);
          for (const a of args) if (a !== null && typeof a === 'object' && typeof a.nodeType === 'number') staleCheck(a);
          if (INSERTS.has(k)) for (const a of args) if (a !== null && typeof a === 'object') noteTree(a);
          const parent = k === 'insertAdjacentHTML' ? this.parentNode || this : null;
          const r = orig.apply(this, args);
          if (ATTRIBUTE.has(k)) note(this);
          if (parent !== null) noteTree(parent);
          return r;
        } }));
      }
      for (const k of SETTERS) {
        const d = getDesc(o, k);
        if (!d || typeof d.set !== 'function' || seen.has('set:' + k)) continue;
        seen.add('set:' + k);
        const orig = d.set;
        define(o, k, Object.assign({}, d, { set: function (v) {
          staleCheck(this);
          const parent = k === 'outerHTML' ? this.parentNode : null;
          orig.call(this, v);
          if (this.nodeType === 2) note(this.ownerElement);
          else if (k === 'id') note(this);
          else if (k === 'innerHTML') noteTree(this);
          else if (parent) noteTree(parent);
        } }));
      }
    }
  }
  let dom = null; // {doc, gen, baseline, touched}

  function serialize(d) { return d.toString(); }

  function flush() {
    if (dom === null || !dom.touched) return;
    const s = serialize(dom.doc);
    if (s === dom.baseline) return;
    if (N.svgGen() !== dom.gen) {
      throw new SumiError('the document was changed by a command while the DOM had unsaved edits; re-run the script');
    }
    try { dom.gen = N.svgReplace(s); } catch (e) { throw wrap(e); }
    dom.baseline = s;
  }

  function ensureDoc() {
    const gen = N.svgGen();
    if (gen === null) throw new SumiError('this session has no SVG document');
    if (dom !== null && dom.gen !== gen) {
      if (dom.touched && serialize(dom.doc) !== dom.baseline) {
        throw new SumiError('the document was changed by a command while the DOM had unsaved edits; re-run the script');
      }
      retire(dom);
      dom = null;
      lazySvg();
    }
    if (dom === null) {
      if (Parser === null) throw new SumiError('the SVG DOM is not loaded');
      const d = new Parser().parseFromString(N.svgText(), 'image/svg+xml');
      N.domParsed();
      dom = { doc: d, gen, baseline: serialize(d), touched: false };
    }
    dom.touched = true;
    return dom.doc;
  }

  function afterWrite() {
    if (dom !== null && N.svgGen() !== dom.gen) {
      retire(dom);
      dom = null;
      lazySvg();
    }
  }

  let inkscapeMode = false;
  function lazySvg() {
    if (!inkscapeMode) return;
    define(G, 'svg', {
      configurable: true,
      enumerable: false,
      get() {
        define(G, 'svg', { value: undefined, writable: true, configurable: true, enumerable: true });
        define(G, '__svgFindById', { value: findById, configurable: true });
        define(G, '__svgNatives', { value: { warn: (w) => N.warn(JS(w)), lineBreaks: (s) => N.lineBreaks(s) }, configurable: true });
        try {
          indirectEval(PRELUDE);
        } catch (e) {
          lazySvg();
          throw e;
        } finally {
          del(G, '__svgFindById');
          del(G, '__svgNatives');
        }
        return G.svg;
      },
      set(v) {
        define(G, 'svg', { value: v, writable: true, configurable: true, enumerable: true });
      },
    });
  }

  // ---- command tree ----
  function mkCmd(name, acc) {
    return function (params) {
      let s;
      if (params === undefined || params === null) s = '{}';
      else {
        s = JS(params);
        if (s === undefined) throw new TypeError(name + ': params must be JSON-serializable');
      }
      if (acc !== 0 && dom !== null && dom.touched) flush();
      let r;
      try {
        r = N.call(name, s);
      } catch (e) {
        if (acc === 2) afterWrite();
        throw wrap(e);
      }
      if (acc === 2) afterWrite();
      return JP(r);
    };
  }

  const sumi = {};
  for (const [name, acc] of JP(CMDS)) {
    const parts = name.split('.');
    let o = sumi;
    for (let i = 0; i < parts.length - 1; i++) {
      if (o[parts[i]] === undefined) o[parts[i]] = {};
      o = o[parts[i]];
    }
    o[parts[parts.length - 1]] = mkCmd(name, acc);
  }
  (function freeze(o) {
    for (const k of Object.keys(o)) if (typeof o[k] === 'object') freeze(o[k]);
    Object.freeze(o);
  })(sumi);

  // ---- console ----
  function fmt(v) {
    if (typeof v === 'string') return v;
    if (v instanceof Error) return v.stack ? String(v.stack) : String(v);
    if (typeof v === 'object' && v !== null) {
      try { const s = JS(v); if (s !== undefined) return s; } catch (e) { /* fall through */ }
    }
    return String(v);
  }
  const logger = (level) => (...args) => { N.log(level, args.map(fmt).join(' ')); };
  const console = Object.freeze({
    log: logger('log'), info: logger('info'), warn: logger('warn'), error: logger('error'),
    debug: logger('log'), trace: logger('log'),
  });

  // ---- fs ----
  function path(p) {
    if (typeof p !== 'string') throw new TypeError('path must be a string');
    return p;
  }
  function viaNative(f) {
    return function (...args) {
      try { return f(...args); } catch (e) { throw wrap(e); }
    };
  }
  function nonNeg(v, what) {
    if (v === undefined || v === null) return -1;
    if (typeof v !== 'number' || !(v >= 0) || !isFinite(v)) throw new TypeError(what + ' must be a non-negative number');
    return Math.floor(v);
  }
  const fs = Object.freeze({
    read: viaNative((p) => N.fsRead(path(p))),
    read_bytes: viaNative((p, o) => {
      const opts = o || {};
      const off = nonNeg(opts.offset, 'offset');
      return N.fsReadBytes(path(p), off < 0 ? 0 : off, nonNeg(opts.length, 'length'));
    }),
    data_uri: viaNative((p) => {
      const b = N.fsReadBytes(path(p), 0, -1);
      const is = (s, at) => [...s].every((c, i) => b[(at || 0) + i] === c.charCodeAt(0));
      const type = is('\x89PNG') ? 'png' : is('\xff\xd8\xff') ? 'jpeg' : is('GIF8') ? 'gif'
        : is('RIFF') && is('WEBP', 8) ? 'webp' : /\.svg$/i.test(p) ? 'svg+xml' : null;
      if (!type) {
        throw wrap({ __sumi: true, code: 'VALIDATION_ERROR', message: p + ' is not a PNG, JPEG, GIF, WebP or SVG image' });
      }
      let s = '';
      for (let i = 0; i < b.length; i += 8190) s += btoa(String.fromCharCode.apply(null, b.subarray(i, i + 8190)));
      return 'data:image/' + type + ';base64,' + s;
    }),
    write: viaNative((p, s) => {
      if (typeof s !== 'string') throw new TypeError('fs.write takes a string; use fs.write_bytes for binary data');
      N.fsWrite(path(p), s);
    }),
    write_bytes: viaNative((p, data) => {
      let buf;
      if (data instanceof ArrayBuffer) buf = data;
      else if (ArrayBuffer.isView(data)) buf = data.buffer.slice(data.byteOffset, data.byteOffset + data.byteLength);
      else throw new TypeError('fs.write_bytes takes a Uint8Array or ArrayBuffer');
      N.fsWriteBytes(path(p), buf);
    }),
    list: viaNative((p) => JP(N.fsList(path(p)))),
    exists: viaNative((p) => N.fsExists(path(p))),
    stat: viaNative((p) => JP(N.fsStat(path(p)))),
    mkdir: viaNative((p) => { N.fsMkdir(path(p)); }),
    remove: viaNative((p) => { N.fsRemove(path(p)); }),
  });

  // ---- globals management ----
  const managed = ['sumi', 'gimp', 'inkscape', 'doc', 'svg', 'params', 'console', 'fs'];
  let base = null; // name -> value of the pristine global object

  // The built-in objects scripts could tamper with (Object.prototype.toJSON = ..., JSON.parse = ...).
  let intrinsics = null; // [[object, Map(key -> descriptor)]]
  let poisoned = false;

  // What the core, the natives and ordinary scripts depend on; restoring every constructor
  // costs several ms per run for little gain.
  function intrinsicTargets() {
    const out = new Set();
    const add = (o) => { if (o !== null && o !== undefined) out.add(o); };
    for (const C of [Object, Function, Array, String, Number, Boolean, Symbol, Error, TypeError,
      RangeError, Promise, Map, Set, RegExp, Date, ArrayBuffer, Uint8Array, BigInt]) {
      add(C);
      add(C.prototype);
    }
    for (const o of [JSON, Reflect]) add(o);
    add(Object.getPrototypeOf(Uint8Array));
    add(Object.getPrototypeOf(Uint8Array).prototype);
    add(Object.getPrototypeOf([][Symbol.iterator]()));
    add(Object.getPrototypeOf(Object.getPrototypeOf([][Symbol.iterator]())));
    return [...out];
  }

  function snapshotIntrinsics() {
    intrinsics = [];
    for (const t of intrinsicTargets()) {
      const m = new Map();
      for (const k of Reflect.ownKeys(t)) m.set(k, getDesc(t, k));
      intrinsics.push([t, m]);
    }
  }

  function same(a, b) {
    return a !== undefined && b !== undefined &&
      Object.is(a.value, b.value) && a.get === b.get && a.set === b.set &&
      a.writable === b.writable && a.enumerable === b.enumerable && a.configurable === b.configurable;
  }

  function restoreIntrinsics() {
    for (const [t, props] of intrinsics) {
      if (!Object.isExtensible(t)) {
        // Frozen or sealed by the script: cannot be repaired in place.
        poisoned = true;
        continue;
      }
      for (const k of Reflect.ownKeys(t)) {
        if (!props.has(k) && !del(t, k)) poisoned = true;
      }
      for (const [k, d] of props) {
        const cur = getDesc(t, k);
        if (same(cur, d)) continue;
        try { define(t, k, d); } catch (e) { poisoned = true; }
        if (!same(getDesc(t, k), d)) poisoned = true;
      }
    }
  }

  function snapshotGlobals() {
    for (const k of managed) del(G, k);
    base = new Map();
    for (const k of names(G)) {
      const d = getDesc(G, k);
      base.set(k, d && 'value' in d ? { v: d.value, d } : null);
    }
    snapshotIntrinsics();
  }

  function cleanup() {
    for (const k of managed) del(G, k);
    for (const k of names(G)) if (!base.has(k)) del(G, k);
    for (const [k, b] of base) {
      if (b === null) continue;
      const d = getDesc(G, k);
      if (!d || !Object.is(d.value, b.v)) define(G, k, b.d);
    }
    restoreIntrinsics();
  }

  const lock = (C) => { Object.freeze(C.prototype); return Object.freeze(C); };
  // Detached documents; installed with the DOM (Inkscape sessions).
  function DOMParserClass() {
    return lock(class DOMParser {
      parseFromString(text, type) {
        if (typeof text !== 'string') throw new TypeError('DOMParser.parseFromString takes a string');
        return new Parser().parseFromString(text, type === undefined ? 'image/svg+xml' : String(type));
      }
    });
  }

  // UTF-8 TextEncoder/TextDecoder, in every backend.
  function installTextCoding() {
    const TextEncoder = lock(class TextEncoder {
      get encoding() { return 'utf-8'; }
      encode(input) {
        const str = input === undefined ? '' : String(input), out = [];
        for (let i = 0; i < str.length; i++) {
          let c = str.charCodeAt(i);
          if (c >= 0xd800 && c <= 0xdbff && i + 1 < str.length) {
            const d = str.charCodeAt(i + 1);
            if (d >= 0xdc00 && d <= 0xdfff) { c = 0x10000 + ((c - 0xd800) << 10) + (d - 0xdc00); i++; }
          }
          if (c >= 0xd800 && c <= 0xdfff) c = 0xfffd;
          if (c < 0x80) out.push(c);
          else if (c < 0x800) out.push(0xc0 | (c >> 6), 0x80 | (c & 63));
          else if (c < 0x10000) out.push(0xe0 | (c >> 12), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63));
          else out.push(0xf0 | (c >> 18), 0x80 | ((c >> 12) & 63), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63));
        }
        return new Uint8Array(out);
      }
    });
    const TextDecoder = lock(class TextDecoder {
      constructor(label) {
        const l = label === undefined ? 'utf-8' : String(label).toLowerCase();
        if (l !== 'utf-8' && l !== 'utf8') throw new RangeError('TextDecoder supports only utf-8');
      }
      get encoding() { return 'utf-8'; }
      decode(input) {
        if (input === undefined) return '';
        let b;
        if (input instanceof ArrayBuffer) b = new Uint8Array(input);
        else if (ArrayBuffer.isView(input)) b = new Uint8Array(input.buffer, input.byteOffset, input.byteLength);
        else throw new TypeError('TextDecoder.decode takes a Uint8Array or ArrayBuffer');
        let s = '';
        for (let i = 0; i < b.length;) {
          const c = b[i];
          const n = c < 0x80 ? 0 : c >= 0xc2 && c < 0xe0 ? 1 : c >= 0xe0 && c < 0xf0 ? 2 : c >= 0xf0 && c < 0xf5 ? 3 : -1;
          let cp = n === 0 ? c : n === 1 ? c & 31 : n === 2 ? c & 15 : c & 7, ok = n >= 0 && i + n < b.length;
          for (let k = 1; ok && k <= n; k++) { const d = b[i + k]; if ((d & 0xc0) !== 0x80) ok = false; else cp = (cp << 6) | (d & 63); }
          if (ok && ((n === 2 && (cp < 0x800 || (cp >= 0xd800 && cp <= 0xdfff))) || (n === 3 && (cp < 0x10000 || cp > 0x10ffff)))) ok = false;
          if (!ok) { s += '\ufffd'; i++; continue; }
          s += String.fromCodePoint(cp); i += n + 1;
        }
        return s;
      }
    });
    for (const [k, v] of [['TextEncoder', TextEncoder], ['TextDecoder', TextDecoder]]) {
      define(G, k, { value: v, writable: false, configurable: false, enumerable: false });
    }
  }

  function setData(k, v) {
    define(G, k, { value: v, writable: true, configurable: true, enumerable: false });
  }

  return {
    // Bundle already evaluated: take DOMParser and hide the loader's globals.
    captureDom() {
      Parser = G.__dom.DOMParser;
      const sampleDoc = new Parser().parseFromString('<svg xmlns="http://www.w3.org/2000/svg"><g>t</g></svg>', 'image/svg+xml');
      guardPrototypes(sampleDoc.documentElement);
      guardPrototypes(sampleDoc.documentElement.firstChild.firstChild);
      guardPrototypes(sampleDoc);
      guardPrototypes(sampleDoc.documentElement.firstChild.getAttributeNode('id') ||
        (sampleDoc.documentElement.setAttribute('id', 's'), sampleDoc.documentElement.getAttributeNode('id')));
      guardPrototypes(sampleDoc.createDocumentFragment());
      delete G.__dom;
      delete G.Intl;
      define(G, 'DOMParser', { value: DOMParserClass(), writable: false, configurable: false, enumerable: false });
      snapshotGlobals();
    },
    snapshot() {
      if (!('TextEncoder' in G)) installTextCoding();
      snapshotGlobals();
    },
    begin(backend, params) {
      cleanup();
      setData('sumi', sumi);
      setData('params', params);
      setData('console', console);
      setData('fs', fs);
      inkscapeMode = backend === 'inkscape';
      if (backend === 'gimp') setData('gimp', sumi.gimp);
      if (inkscapeMode) {
        setData('inkscape', sumi.inkscape);
        define(G, 'doc', { configurable: true, enumerable: false, get: ensureDoc });
        lazySvg();
        ids = null;
        if (dom !== null) dom.touched = false;
      } else {
        dom = null;
      }
    },
    // mode 0: commit (flush DOM edits); 1: probe (flush, then forget the DOM); 2: failure.
    finish(mode) {
      try {
        if (mode === 0) flush();
        else if (mode === 1) { flush(); dom = null; }
        else dom = null;
      } finally {
        if (mode !== 0) dom = null;
        inkscapeMode = false;
        cleanup();
      }
    },
    isPoisoned() { return poisoned; },
    dropDom() { dom = null; },
    hasDom() { return dom !== null; },
  };
})
