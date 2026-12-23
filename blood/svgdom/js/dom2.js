// doc for Inkscape sessions: the tree lives in the daemon (dom.blood) and these objects are handles into it.
(function () {
const compile = globalThis.__compile;
const STY = globalThis.__svgdomStyle;
const TEXTS = globalThis.__svgdomTexts;
const SumiError = STY.SumiError;
const ELEMENT = 1, ATTRIBUTE = 2, TEXT = 3, CDATA = 4, PI = 7, COMMENT = 8, DOCUMENT = 9, DOCTYPE = 10, FRAGMENT = 11;
const XMLNS_NS = 'http://www.w3.org/2000/xmlns/';
const XML_NS = 'http://www.w3.org/XML/1998/namespace';

class SyntaxErr extends Error {
  constructor(m) { super(m); this.name = 'SyntaxError'; }
}
class StaleError extends Error {
  constructor(m) { super(m); this.name = 'SumiError'; }
}

// The current tree's epoch; -1 until a run first touches the document, and again after a command replaced it.
const T = { epoch: -1 };
function cur() { if (T.epoch < 0) T.epoch = __d_root()[0]; return T.epoch; }
const cache = new Map();
const PROPS0 = new Map(); // handle -> the names an earlier run set on it
const OWN = ['nodeType', 'localName', 'target', '_e', '_id', '_ns'];
// Collections are plain arrays; these descriptors make the members they lack throw, filled in below.
const LIST_PROTO = {};
const ATTRS_PROTO = {};
function list(a) { return Object.defineProperties(a, LIST_PROTO); }

function W(e, id) {
  if (id < 0) return null;
  if (id === 0 && e === T.epoch) return MAIN;
  const k = e * 4294967296 + id;
  let w = cache.get(k);
  if (w === undefined) {
    const info = __d_info(e, id);
    const kind = info[0];
    w = kind === ELEMENT ? new Element(e, id, info[1]) : kind === DOCUMENT ? new Document(e, id) : kind === FRAGMENT ? new Fragment(e, id) : new CharData(e, id, kind, info[1]);
    if (info[2] !== undefined) Object.defineProperty(w, '_ns', { value: info[2] });
    if (info.length > 3) {
      const names = info.slice(3);
      PROPS0.set(w, names);
      for (const name of names) expandoTrap(w, name);
    }
    cache.set(k, w);
  }
  return w;
}
function expandoTrap(w, name) {
  Object.defineProperty(w, name, {
    get() { throw new SumiError(STY.fill(TEXTS.expando, { member: name, kebab: STY.kebab(name) })); },
    set(v) { Object.defineProperty(this, name, { value: v, writable: true, enumerable: true, configurable: true }); },
    configurable: true,
  });
}
// At the end of a run that keeps its edits: unknown style names fail it, and properties set on handles are kept
// with their nodes so a later run's read of them can be refused.
function endRun() {
  STY.checkStyles();
  cache.forEach((w) => {
    if (w._e !== T.epoch) return;
    const names = Object.keys(w).filter((n) => OWN.indexOf(n) < 0);
    const before = PROPS0.get(w) || [];
    if (names.length === before.length && names.every((n, i) => n === before[i])) return;
    // One string: a spread into a host call costs ~0.6 ms in Psychoscript.
    __d_props(w._e, w._id, names.join('\u0000'));
  });
}
const isNode = (n) => n !== null && typeof n === 'object' && typeof n._id === 'number';
function staleThrow(node) {
  const id = node.nodeType === ELEMENT ? __d_attr(node._e, node._id, 'id') : null;
  const what = node.nodeType === ELEMENT ? '<' + node.localName + (id ? ' id="' + id + '"' : '') + '>' : 'a node';
  throw new StaleError('stale element: ' + what + ' belongs to the document before the last inkscape.* command, ' +
    'which replaced the DOM; writes to it would be lost. Re-find it after the command, e.g. svg.byId(id)');
}

class Node {
  constructor(e, id, type) {
    if (e !== null) Object.defineProperty(this, '_e', { value: e });
    Object.defineProperty(this, '_id', { value: id });
    this.nodeType = type;
  }
  get ownerDocument() { return this.nodeType === DOCUMENT ? null : W(this._e, __d_doc(this._e, this._id)); }
  get parentNode() { return W(this._e, __d_parent(this._e, this._id)); }
  get parentElement() { const p = this.parentNode; return p && p.nodeType === ELEMENT ? p : null; }
  get childNodes() { const e = this._e; return list(__d_kids(e, this._id).map((k) => W(e, k))); }
  get _kids() { return this.childNodes; }
  get children() { const e = this._e; return list(__d_kids(e, this._id).map((k) => W(e, k)).filter((k) => k.nodeType === ELEMENT)); }
  get childElementCount() { return this.children.length; }
  get firstChild() { return W(this._e, __d_first(this._e, this._id, 0, 0)); }
  get lastChild() { return W(this._e, __d_first(this._e, this._id, 1, 0)); }
  get firstElementChild() { return W(this._e, __d_first(this._e, this._id, 0, 1)); }
  get lastElementChild() { return W(this._e, __d_first(this._e, this._id, 1, 1)); }
  get nextSibling() { return W(this._e, __d_sib(this._e, this._id, 1, 0)); }
  get previousSibling() { return W(this._e, __d_sib(this._e, this._id, 0, 0)); }
  get nextElementSibling() { return W(this._e, __d_sib(this._e, this._id, 1, 1)); }
  get previousElementSibling() { return W(this._e, __d_sib(this._e, this._id, 0, 1)); }
  get textContent() {
    const t = this.nodeType;
    if (t === DOCUMENT || t === FRAGMENT) return null;
    if (t === ELEMENT) return __d_text(this._e, this._id);
    return __d_data(this._e, this._id);
  }
  set textContent(v) {
    this._write();
    const s = v === null || v === undefined ? '' : String(v);
    if (this.nodeType === ELEMENT || this.nodeType === FRAGMENT || this.nodeType === DOCUMENT) __d_settext(this._e, this._id, s);
    else __d_setdata(this._e, this._id, s);
  }
  get nodeValue() { return this.nodeType === ELEMENT || this.nodeType === DOCUMENT || this.nodeType === FRAGMENT ? null : __d_data(this._e, this._id); }
  set nodeValue(v) { if (this.nodeValue !== null) { this._write(); __d_setdata(this._e, this._id, String(v)); } }
  _write() { if (this._e !== cur()) staleThrow(this); }
  _insert(n, ref) {
    if (!isNode(n)) throw new TypeError('the argument is not a Node');
    this._write();
    if (n._e !== cur()) staleThrow(n);
    const r = __d_insert(this._e, this._id, n._id, ref === null || ref === undefined ? -1 : ref._id);
    if (r !== null) throw new Error(r);
    return n;
  }
  appendChild(n) { return this._insert(n, null); }
  insertBefore(n, ref) { return this._insert(n, ref === undefined ? null : ref); }
  removeChild(n) {
    if (!isNode(n) || n.parentNode !== this) throw new Error('NotFoundError: the node is not a child of this node');
    this._write();
    __d_remove(this._e, n._id);
    return n;
  }
  replaceChild(n, old) { this.insertBefore(n, old); return this.removeChild(old); }
  _nodes(args) {
    const d = this.nodeType === DOCUMENT ? this : this.ownerDocument;
    return args.map((a) => (isNode(a) ? a : d.createTextNode(String(a))));
  }
  append(...args) { for (const n of this._nodes(args)) this._insert(n, null); }
  prepend(...args) { const ref = this.firstChild; for (const n of this._nodes(args)) this._insert(n, ref); }
  replaceChildren(...args) { this._write(); __d_clear(this._e, this._id); this.append(...args); }
  remove() { if (this.parentNode) { this._write(); __d_remove(this._e, this._id); } }
  before(...args) { const p = this.parentNode; if (p) for (const n of this._nodes(args)) p._insert(n, this); }
  after(...args) { const p = this.parentNode; if (!p) return; const ref = this.nextSibling; for (const n of this._nodes(args)) p._insert(n, ref); }
  replaceWith(...args) { const p = this.parentNode; if (!p) return; const ref = this.nextSibling; this.remove(); for (const n of this._nodes(args)) p._insert(n, ref); }
  hasChildNodes() { return __d_nkids(this._e, this._id) > 0; }
  contains(n) { for (; n; n = n.parentNode) if (n === this) return true; return false; }
  getRootNode() { let n = this; for (let p = n.parentNode; p; p = n.parentNode) n = p; return n; }
  get isConnected() { return __d_attached(this._e, this._id); }
  querySelector(s) {
    const q = simple(s);
    if (q !== null) return W(this._e, __d_select(this._e, this._id, 1, q[0], q[1], q[2], q[3], q[4], q[5]));
    const m = compile(s); return first(this, m);
  }
  querySelectorAll(s) {
    const q = simple(s);
    if (q !== null) { const e = this._e; return list(__d_select(e, this._id, 0, q[0], q[1], q[2], q[3], q[4], q[5]).map((k) => W(e, k))); }
    const m = compile(s); const out = []; all(this, m, out); return list(out);
  }
  getElementsByTagName(t) { return this.querySelectorAll(t === '*' ? '*' : String(t).replace(/:/g, '\\:')); }
  normalize() {}
  isSameNode(n) { return n === this; }
  isEqualNode(n) { return isNode(n) && n.nodeType === this.nodeType && __d_ser(n._e, n._id, 0) === __d_ser(this._e, this._id, 0); }
  getElementsByClassName(names) {
    const cs = String(names).split(' ').filter((c) => c !== '');
    return cs.length ? this.querySelectorAll(cs.map((c) => '.' + c.replace(/([^-\w])/g, '\\$1')).join('')) : list([]);
  }
  getElementsByTagNameNS(ns, local) {
    return list(this.querySelectorAll('*').filter((e) => (local === '*' || e.localName.slice(e.localName.indexOf(':') + 1) === local) && (ns === '*' || e.namespaceURI === ns)));
  }
}
for (const [k, v] of [['ELEMENT_NODE', 1], ['ATTRIBUTE_NODE', 2], ['TEXT_NODE', 3], ['CDATA_SECTION_NODE', 4], ['COMMENT_NODE', 8], ['DOCUMENT_NODE', 9], ['DOCUMENT_TYPE_NODE', 10], ['DOCUMENT_FRAGMENT_NODE', 11]]) {
  Object.defineProperty(Node.prototype, k, { value: v, enumerable: true });
}
Node.ELEMENT_NODE = ELEMENT; Node.ATTRIBUTE_NODE = ATTRIBUTE; Node.TEXT_NODE = TEXT; Node.CDATA_SECTION_NODE = CDATA;
Node.COMMENT_NODE = COMMENT; Node.DOCUMENT_NODE = DOCUMENT; Node.DOCUMENT_FRAGMENT_NODE = FRAGMENT;

class CharData extends Node {
  constructor(e, id, kind, target) {
    super(e, id, kind);
    this.localName = kind === TEXT ? '#text' : kind === COMMENT ? '#comment' : kind === CDATA ? '#cdata-section' : target;
    if (kind === PI) this.target = target;
  }
  get nodeName() { return this.localName; }
  get data() { return __d_data(this._e, this._id); }
  set data(v) { this._write(); __d_setdata(this._e, this._id, String(v)); }
  get length() { return this.data.length; }
  cloneNode() { return W(this._e, __d_clone(this._e, this._id, 0)); }
  toString() { return __d_ser(this._e, this._id, 0); }
}

class Attr {
  constructor(el, name) { this._el = el; this.name = name; this.nodeType = ATTRIBUTE; }
  get localName() { return this.name; }
  get ownerElement() { return this._el; }
  get ownerDocument() { return this._el.ownerDocument; }
  get value() { const v = this._el.getAttribute(this.name); return v === null ? '' : v; }
  set value(v) { this._el.setAttribute(this.name, v); }
  get nodeValue() { return this.value; }
  get textContent() { return this.value; }
  toString() { return this.name + '="' + this.value + '"'; }
}

class Element extends Node {
  constructor(e, id, name) { super(e, id, ELEMENT); this.localName = name; }
  get tagName() { return this.localName; }
  get nodeName() { return this.localName; }
  get prefix() { const i = this.localName.indexOf(':'); return i > 0 ? this.localName.slice(0, i) : null; }
  get namespaceURI() { return this._ns !== undefined ? this._ns : this.lookupNamespaceURI(this.prefix); }
  lookupNamespaceURI(prefix) {
    if (prefix === 'xml') return XML_NS;
    if (prefix === 'xmlns') return XMLNS_NS;
    const attr = prefix ? 'xmlns:' + prefix : 'xmlns';
    for (let n = this; n && n.nodeType === ELEMENT; n = n.parentNode) {
      const v = n.getAttribute(attr);
      if (v !== null) return v || null;
    }
    return null;
  }
  get style() { return STY.styleOf(this); }
  set style(v) { throw new SumiError(TEXTS.style_assign); }
  get classList() { return new STY.TokenList(this); }
  get ownerSVGElement() { for (let n = this.parentNode; n && n.nodeType === ELEMENT; n = n.parentNode) if (n.localName === 'svg') return n; return null; }
  get id() { const v = this.getAttribute('id'); return v === null ? '' : v; }
  set id(v) { this.setAttribute('id', v); }
  get className() { const v = this.getAttribute('class'); return v === null ? '' : v; }
  set className(v) { this.setAttribute('class', v); }
  _pairs() { return __d_attrs(this._e, this._id); }
  get attributes() { const p = this._pairs(); const out = []; for (let i = 0; i < p.length; i += 2) out.push(new Attr(this, p[i])); return Object.defineProperties(out, ATTRS_PROTO); }
  getAttribute(n) { return __d_attr(this._e, this._id, String(n)); }
  getAttributeNames() { const p = this._pairs(); const out = []; for (let i = 0; i < p.length; i += 2) out.push(p[i]); return out; }
  hasAttribute(n) { return this.getAttribute(n) !== null; }
  hasAttributes() { return this._pairs().length > 0; }
  getAttributeNode(n) { return this.hasAttribute(n) ? new Attr(this, String(n)) : null; }
  _nsName(ns, local) {
    if (ns === null || ns === undefined || ns === '') return local;
    for (const name of this.getAttributeNames()) {
      const i = name.indexOf(':');
      if (i > 0 && name.slice(i + 1) === local && this.lookupNamespaceURI(name.slice(0, i)) === ns) return name;
    }
    return null;
  }
  getAttributeNS(ns, local) { const n = this._nsName(ns, local); return n === null ? null : this.getAttribute(n); }
  hasAttributeNS(ns, local) { return this.getAttributeNS(ns, local) !== null; }
  setAttribute(n, v) {
    this._write();
    const name = String(n);
    if (!/^[A-Za-z_:][-\w.:]*$/.test(name)) throw new Error("InvalidCharacterError: '" + name + "' is not a valid attribute name");
    __d_set(this._e, this._id, name, v === undefined ? '' : String(v));
  }
  setAttributeNS(ns, q, v) { this.setAttribute(q, v); }
  removeAttribute(n) { this._write(); __d_rmattr(this._e, this._id, String(n)); }
  removeAttributeNS(ns, local) { const n = this._nsName(ns, local); if (n !== null) this.removeAttribute(n); }
  toggleAttribute(n, force) {
    const has = this.hasAttribute(n);
    if (has && force !== true) { this.removeAttribute(n); return false; }
    if (!has && force !== false) { this.setAttribute(n, ''); return true; }
    return has;
  }
  setAttributeNode(a) { const old = this.getAttributeNode(a.name); this.setAttribute(a.name, a.value); return old; }
  setAttributeNodeNS(a) { return this.setAttributeNode(a); }
  removeAttributeNode(a) { if (!a || !this.hasAttribute(a.name)) throw new Error('NotFoundError: the attribute is not on this element'); this.removeAttribute(a.name); return a; }
  matches(s) { return compile(s)(this, null); }
  closest(s) { const m = compile(s); for (let n = this; n && n.nodeType === ELEMENT; n = n.parentNode) if (m(n, null)) return n; return null; }
  cloneNode(deep) { return W(this._e, __d_clone(this._e, this._id, deep ? 1 : 0)); }
  get innerHTML() { return __d_ser(this._e, this._id, 1); }
  set innerHTML(v) {
    this._write();
    const f = frag(this, String(v));
    __d_clear(this._e, this._id);
    this._insert(f, null);
  }
  get outerHTML() { return this.toString(); }
  set outerHTML(v) {
    const p = this.parentNode;
    if (!p) throw new Error('NoModificationAllowedError: the element has no parent');
    p._insert(frag(this, String(v)), this);
    this.remove();
  }
  insertAdjacentHTML(where, html) { this._adjacent(where, frag(this, String(html))); }
  insertAdjacentText(where, text) { this._adjacent(where, this.ownerDocument.createTextNode(String(text))); }
  insertAdjacentElement(where, el) { this._adjacent(where, el); return el; }
  _adjacent(where, n) {
    switch (String(where).toLowerCase()) {
      case 'beforebegin': { const p = this.parentNode; if (p) p._insert(n, this); break; }
      case 'afterbegin': this._insert(n, this.firstChild); break;
      case 'beforeend': this._insert(n, null); break;
      case 'afterend': { const p = this.parentNode; if (p) p._insert(n, this.nextSibling); break; }
      default: throw new SyntaxErr("insertAdjacent: '" + where + "' is not beforebegin, afterbegin, beforeend or afterend");
    }
  }
  toString() { return __d_ser(this._e, this._id, 0); }
}
function frag(ctx, html) {
  const r = __d_frag(ctx._e, ctx._id, html);
  if (typeof r === 'string') throw new SyntaxErr(r);
  return W(ctx._e, r);
}

class Fragment extends Node {
  constructor(e, id) { super(e, id, FRAGMENT); this.localName = '#document-fragment'; }
  get nodeName() { return '#document-fragment'; }
  getElementById(id) { return W(this._e, __d_byid(this._e, this._id, String(id))); }
  cloneNode(deep) { return W(this._e, __d_clone(this._e, this._id, deep ? 1 : 0)); }
  toString() { return __d_ser(this._e, this._id, 1); }
}

class Document extends Node {
  constructor(e, id) { super(e, id, DOCUMENT); this.localName = '#document'; }
  get nodeName() { return '#document'; }
  get documentElement() { return this.firstElementChild; }
  get doctype() { for (const k of this.childNodes) if (k.nodeType === DOCTYPE) return k; return null; }
  _make(kind, s) { return W(this._e, __d_create(this._e, 0, this._id, kind, s)); }
  createElement(name) { return this._make(ELEMENT, String(name)); }
  createElementNS(ns, q) { return W(this._e, __d_create(this._e, 0, this._id, ELEMENT, String(q), ns === null || ns === undefined ? null : String(ns))); }
  createTextNode(s) { return this._make(TEXT, String(s)); }
  createComment(s) { return this._make(COMMENT, String(s)); }
  createCDATASection(s) { return this._make(CDATA, String(s)); }
  createDocumentFragment() { return this._make(FRAGMENT, ''); }
  importNode(n, deep) { return n.cloneNode(!!deep); }
  getElementById(id) { return W(this._e, __d_byid(this._e, this._id, String(id))); }
  cloneNode(deep) { return W(this._e, __d_clone(this._e, this._id, deep ? 1 : 0)); }
  toString() { return __d_ser(this._e, this._id, 0); }
}

class DOMParser {
  parseFromString(text, type) {
    if (typeof text !== 'string') throw new TypeError('DOMParser.parseFromString takes a string');
    const e = cur();
    const r = __d_newdoc(e, 0, text);
    if (typeof r === 'string') throw new SyntaxErr(r);
    return W(e, r);
  }
}

// Selectors the tree matches itself: [tag][#id][.class][[attr op "value"]], one of each at most.
const SIMPLE = new Map();
const NAME = '((?:[-\\w\\u00a0-\\uffff]|\\\\.)+)';
const SIMPLE_RE = new RegExp('^\\s*' + NAME + '?(?:#' + NAME + ')?(?:\\.' + NAME + ')?(?:\\[\\s*' + NAME + '\\s*(?:([~|^$*]?=)\\s*(?:"([^"\\\\]*)"|\'([^\'\\\\]*)\'|' + NAME + '))?\\s*\\])?\\s*$');
const unesc = (x) => (x === undefined ? '' : x.replace(/\\(.)/g, '$1'));
function simple(sel) {
  const key = String(sel);
  let q = SIMPLE.get(key);
  if (q === undefined) {
    const m = SIMPLE_RE.exec(key);
    q = m === null || !(m[1] || m[2] || m[3] || m[4]) || key.indexOf('*') >= 0 && !m[5] ? null
      : [unesc(m[1]), unesc(m[2]), unesc(m[3]), unesc(m[4]), m[4] ? (m[5] || '') : '', m[6] !== undefined ? m[6] : m[7] !== undefined ? m[7] : unesc(m[8])];
    SIMPLE.set(key, q);
  }
  return q;
}
function first(root, m) {
  const e = root._e;
  for (const id of __d_desc(e, root._id)) { const w = W(e, id); if (m(w, root)) return w; }
  return null;
}
function all(root, m, out) {
  const e = root._e;
  for (const id of __d_desc(e, root._id)) { const w = W(e, id); if (m(w, root)) out.push(w); }
}

// `doc`: one object for the whole run, always the current tree, parsed the first time it is used.
const MAIN = new Document(null, 0);
Object.defineProperty(MAIN, '_e', { get: cur });

const PROTO = { node: Node.prototype, element: Element.prototype, document: Document.prototype, text: CharData.prototype };
const ERRORS = { SumiError, TypeError };
for (const r of TEXTS.removed) {
  const msg = STY.fill(TEXTS.removed_format, r);
  const E = ERRORS[r.error || 'SumiError'];
  const d = { get() { throw new E(msg); }, configurable: true };
  if (r.on === 'list') { LIST_PROTO[r.member] = d; ATTRS_PROTO[r.member] = d; }
  else if (r.on === 'attributes') ATTRS_PROTO[r.member] = d;
  else Object.defineProperty(PROTO[r.on], r.member, d);
}
for (const m of TEXTS.attr_node_members) {
  const msg = STY.fill(TEXTS.attr_as_node, { member: m });
  Object.defineProperty(Attr.prototype, m, { get() { throw new SumiError(msg); }, configurable: true });
}
const hide = (k, v) => Object.defineProperty(globalThis, k, { value: v, enumerable: false });
hide('__DOMParser', DOMParser);
hide('__T', T);
hide('__W', W);
hide('__svgdomEndRun', endRun);
hide('__svgdomMain', MAIN);
Object.freeze(DOMParser.prototype);
Object.freeze(DOMParser);
})();
