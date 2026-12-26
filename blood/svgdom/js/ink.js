// What an Inkscape session adds to a run: `doc`, `svg`, `inkscape` and `DOMParser`, and the hooks the
// core calls around commands and at the end of the run. The tree is held by the daemon.
(function () {
  const T = globalThis.__T;
  const MAIN = globalThis.__svgdomMain;
  const endRun = globalThis.__svgdomEndRun;
  const Parser = globalThis.__DOMParser;
  const prelude = globalThis.__svgdomPrelude;
  const TEXTS = globalThis.__svgdomTexts;
  const gen = globalThis.__svgdom_gen, warn = globalThis.__svgdom_warn, breaks = globalThis.__svgdom_breaks,
    hyphenate = globalThis.__svgdom_hyphenate;
  for (const k of ['__T', '__W', '__svgdomMain', '__svgdomEndRun', '__DOMParser', '__svgdomPrelude', '__svgdomTexts', '__compile',
    '__svgdomStyle', '__svgdom_gen', '__svgdom_warn', '__svgdom_breaks', '__svgdom_hyphenate']) {
    try { delete globalThis[k]; } catch (e) { /* kept hidden */ }
  }

  // api: {host(r) → r or throws the SumiError the daemon sent, SumiError, access: {command: 0 none | 1 read | 2 write}}
  function install(api) {
    const SumiError = api.SumiError;
    const touched = () => T.epoch >= 0;
    function flush() { if (touched()) api.host(__d_flush()); }
    let codes = null;
    let mark = null; // [generation, dirty] before a command that does not flush
    const hooks = {
      before(name) {
        const acc = api.access[name] || 0;
        if (acc !== 0) flush();
        mark = [gen(), acc === 0 && touched() && __d_dirty()];
      },
      after(name, threw) {
        const acc = api.access[name] || 0;
        const [g, dirty] = mark;
        mark = null;
        if (gen() !== g) {
          if (dirty) throw new SumiError(TEXTS.changed_under_edits.replace(/\{command\}/g, name));
          T.epoch = -1;
        } else if (threw && acc === 2) {
          T.epoch = -1;
        }
      },
      // mode 0: the run keeps its edits; 1: a probe (they are shown, then dropped); 2: the run failed.
      finish(mode) {
        if (mode !== 2 && touched()) {
          endRun();
          flush();
        }
        T.epoch = -1;
      },
    };
    const values = (inkscape) => ({
      doc: MAIN,
      svg: prelude(inkscape, { warn: (w) => warn(JSON.stringify(w)), lineBreaks: (s) => breaks(s),
        hyphenate: (s, lang) => api.host(hyphenate(s, lang)), codes: () => codes ??= api.codes() }),
      inkscape,
      DOMParser: Parser,
    });
    return { names: ['doc', 'svg', 'inkscape', 'DOMParser'], values, hooks };
  }
  Object.defineProperty(globalThis, '__svgdom', { value: install, configurable: true });
})();
