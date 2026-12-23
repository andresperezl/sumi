// The tree is held by the daemon; dom2.js gives handles into it.
(function () {
  class SumiError extends Error {
    constructor(message) { super(message); this.name = 'SumiError'; }
  }
  function wrap(e) {
    if (e !== null && typeof e === 'object' && e.__sumi === true) {
      const x = new SumiError(e.message);
      x.code = e.code;
      x.retryable = !!e.retryable;
      if (e.fix_hint !== undefined) x.fix_hint = e.fix_hint;
      if (e.details !== undefined) x.details = e.details;
      x.sumi = { code: e.code, message: e.message, retryable: !!e.retryable };
      return x;
    }
    return e;
  }
  const Parser = globalThis.__DOMParser;
  const T = globalThis.__T;
  let dom = null; // {doc}
  function load() {
    const r = __d_root();
    T.epoch = r[0];
    const d = globalThis.__W(r[0], r[1]);
    dom = { doc: d };
    globalThis.doc = d;
    if (globalThis.__bindDoc) globalThis.__bindDoc(d);
  }
  function flush() {
    if (dom === null) return;
    try { __d_flush(); } catch (e) { throw wrap(e); }
  }
  function rebind() {
    if (dom === null) return;
    const r = __d_root();
    if (r[0] !== T.epoch) load();
  }
  function mkCmd(name, acc) {
    return function (params) {
      const s = params === undefined || params === null ? '{}' : JSON.stringify(params);
      if (s === undefined) throw new TypeError(name + ': params must be JSON-serializable');
      if (acc !== 0) flush();
      const dirty = acc === 0 && dom !== null && __d_dirty();
      const g = __svgGen();
      let r;
      try { r = __cmd(name, s); } catch (e) { if (acc === 2) rebind(); throw wrap(e); }
      if (__svgGen() !== g) {
        if (dirty) throw new SumiError('the document was changed by a command while the DOM had unsaved edits; re-run the script');
        rebind();
      }
      return JSON.parse(r);
    };
  }
  const sumi = {};
  for (const [name, acc] of __CMDS) {
    const parts = name.split('.');
    let o = sumi;
    for (let i = 0; i < parts.length - 1; i++) { if (o[parts[i]] === undefined) o[parts[i]] = {}; o = o[parts[i]]; }
    o[parts[parts.length - 1]] = mkCmd(name, acc);
  }
  globalThis.sumi = sumi;
  globalThis.inkscape = sumi.inkscape;
  globalThis.DOMParser = Parser;
  Object.defineProperty(globalThis, '__svgNatives', { enumerable: false, value: { warn: (w) => __warn(JSON.stringify(w)), lineBreaks: (s) => __lineBreaks(s) } });
  Object.defineProperty(globalThis, '__core', { enumerable: false, value: {
    begin(useDoc) { if (useDoc) load(); },
    finish(mode) { if (mode !== 2) { if (dom !== null) globalThis.__svgdomEndRun(); flush(); } dom = null; },
  } });
})();
