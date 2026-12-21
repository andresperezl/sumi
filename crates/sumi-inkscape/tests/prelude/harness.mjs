// Runs the svg prelude against the vendored linkedom bundle in a bare vm context.
// usage: node harness.mjs <linkedom.bundle.js> <svg_prelude.js>
import vm from "node:vm";
import fs from "node:fs";
import assert from "node:assert/strict";

const [bundlePath, preludePath] = process.argv.slice(2);
// The bundle decodes its entity tables with atob() while loading; QuickJS has none, so the engine
// must provide one.
const ctx = vm.createContext({ atob: (s) => Buffer.from(s, "base64").toString("binary") });
vm.runInContext(fs.readFileSync(bundlePath, "utf8"), ctx);
const queries = [];
ctx.inkscape = {
  query(p) {
    queries.push(p);
    const items = p.ids.filter((i) => i !== "nobox").map((id) => ({ id, x: 1, y: 2, width: 3, height: 4 }));
    return { items };
  },
};
// Stands in for the engine's line breaker: after spaces, and between CJK characters.
ctx.__svgNatives = {
  warn() {},
  lineBreaks: (s) => s.match(/(?:[\u3040-\u9fff][。、]*|[^\s\u3040-\u9fff]+)\s*/g) || [],
};
vm.runInContext(fs.readFileSync(preludePath, "utf8"), ctx);

const run = (code) => {
  const v = vm.runInContext("{" + code + "\n}", ctx);
  return v === undefined ? undefined : JSON.parse(JSON.stringify(v)); // detach from the vm realm
};
const load = (text) => {
  ctx.__text = text;
  run(`globalThis.doc = new __dom.DOMParser().parseFromString(__text, 'image/svg+xml')`);
};
const BASE = `<svg xmlns="http://www.w3.org/2000/svg" width="210mm" height="297mm" viewBox="0 0 210 297"><g id="g1"><rect id="e1" x="1" y="2" width="3" height="4"/></g></svg>`;
let n = 0;
const test = (name, fn) => {
  load(BASE);
  fn();
  n++;
};

test("el: namespace, ids, attrs, parent", () => {
  const out = run(`
    const r = svg.el('rect', {x: 1, y: 2.5, width: 10, height: 'a', skip: null, gone: undefined});
    const c = svg.el('circle', {id: 'mine', r: 4}, 'g1');
    const c2 = svg.el('circle', {r: 4}, svg.byId('g1'));
    ({ns: r.namespaceURI, id: r.getAttribute('id'), idc: c.getAttribute('id'), pc: c.parentNode.getAttribute('id'),
      id2: c2.getAttribute('id'), skip: r.hasAttribute('skip'), y: r.getAttribute('y'), xml: svg.toString()})`);
  assert.equal(out.ns, "http://www.w3.org/2000/svg");
  assert.equal(out.id, "rect1");
  assert.equal(out.idc, "mine");
  assert.equal(out.pc, "g1");
  assert.equal(out.id2, "circle1");
  assert.equal(out.skip, false);
  assert.equal(out.y, "2.5");
  assert.match(out.xml, /<rect id="rect1" x="1" y="2.5" width="10" height="a"\s*\/>/);
});

test("ids are unique even against raw DOM edits", () => {
  const ids = run(`
    const a = doc.createElementNS('http://www.w3.org/2000/svg', 'rect'); a.setAttribute('id', 'rect1'); svg.root.appendChild(a);
    const b = doc.createElementNS('http://www.w3.org/2000/svg', 'rect'); b.setAttribute('id', 'rect2'); svg.root.appendChild(b);
    const made = []; for (let i = 0; i < 5; i++) made.push(svg.el('rect', {}).getAttribute('id'));
    made.push(svg.uid(), svg.uid('foo'), svg.uid('e'));
    made`);
  assert.equal(new Set(ids).size, ids.length, ids.join());
  assert.ok(!ids.slice(0, 5).some((i) => i === "rect1" || i === "rect2"));
  assert.ok(!ids.includes("e1"), "existing id e1 must not be reused");
  assert.match(ids[6], /^foo\d+$/);
  const all = run(`Array.from(doc.querySelectorAll('*')).map(e => e.getAttribute('id')).filter(Boolean)`);
  assert.equal(new Set(all).size, all.length, "document ids are unique");
});

test("text and path", () => {
  const out = run(`
    const t = svg.text('Hi & <you>', {x: 5, y: 6, 'font-size': 12});
    const p = svg.path('M0 0L10 10', {stroke: 'red'}, 'g1');
    ({t: svg.toString(), tid: t.getAttribute('id'), pid: p.getAttribute('id'), d: p.getAttribute('d'), ptag: p.tagName})`);
  assert.match(out.t, /<text id="text1" x="5" y="6" font-size="12">Hi &amp; &lt;you&gt;<\/text>/);
  assert.equal(out.pid, "path1");
  assert.equal(out.d, "M0 0L10 10");
  assert.equal(out.ptag, "path");
});

test("layers", () => {
  const out = run(`
    const none = svg.layer('Nope', {create: false});
    const l = svg.layer('Background');
    const again = svg.layer('Background');
    const l2 = svg.layer('Top');
    const r = svg.el('rect', {}, l);
    ({none, same: l === again, count: svg.layers().length, labels: svg.layers().map(x => x.getAttribute('inkscape:label')),
      mode: l.getAttribute('inkscape:groupmode'), id: l.getAttribute('id'), xml: svg.toString(), parent: r.parentNode === l,
      fresh: svg.layer('Top', {create: false}) === l2})`);
  assert.equal(out.none, null);
  assert.equal(out.same, true);
  assert.equal(out.count, 2);
  assert.deepEqual(out.labels, ["Background", "Top"]);
  assert.equal(out.mode, "layer");
  assert.equal(out.parent, true);
  assert.equal(out.fresh, true);
  assert.match(out.xml, /xmlns:inkscape="http:\/\/www\.inkscape\.org\/namespaces\/inkscape"/);
  assert.match(out.xml, /inkscape:groupmode="layer"/);
});

test("existing layers from a parsed Inkscape document", () => {
  load(`<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape"><g id="l1" inkscape:groupmode="layer" inkscape:label="Ink"/><g id="notlayer"/></svg>`);
  const out = run(`({n: svg.layers().length, hit: svg.layer('Ink', {create: false}).getAttribute('id'), q: svg.$('[inkscape\\\\:label="Ink"]').getAttribute('id')})`);
  assert.deepEqual(out, { n: 1, hit: "l1", q: "l1" });
});

test("style merges, removes, and survives ; inside url()", () => {
  const out = run(`
    const e = svg.byId('e1');
    svg.style(e, {fill: 'red', 'stroke-width': 3});
    const a = e.getAttribute('style');
    svg.style(e, {fill: 'blue', stroke: null, opacity: 0.5});
    const b = e.getAttribute('style');
    e.setAttribute('style', "fill:url(data:image/svg+xml;base64,AAA=);font-family:'a;b'");
    svg.style(e, {stroke: 'none'});
    const c = e.getAttribute('style');
    svg.style(e, {fill: null, 'font-family': null, stroke: null});
    const d = e.hasAttribute('style');
    const f = svg.style('g1', {display: 'none'}) === svg.byId('g1');
    const made = svg.el('rect', {style: {fill: '#fff', stroke: undefined, opacity: 1}}).getAttribute('style');
    ({a, b, c, d, f, made})`);
  assert.equal(out.a, "fill:red;stroke-width:3");
  assert.equal(out.b, "fill:blue;stroke-width:3;opacity:0.5");
  assert.equal(out.c, "fill:url(data:image/svg+xml;base64,AAA=);font-family:'a;b';stroke:none");
  assert.equal(out.d, false);
  assert.equal(out.f, true);
  assert.equal(out.made, "fill:#fff;opacity:1");
});

test("bbox assigns an id and queries inkscape", () => {
  queries.length = 0;
  const out = run(`
    const r = svg.el('rect', {id: undefined}); r.removeAttribute('id');
    const b = svg.bbox(r);
    const b2 = svg.bbox('e1');
    let err = null; try { svg.bbox(svg.el('rect', {id: 'nobox'})); } catch (e) { err = e.message; }
    let err2 = null; try { svg.bbox('missing'); } catch (e) { err2 = e.message; }
    ({b, b2, id: r.getAttribute('id'), err, err2})`);
  assert.deepEqual(out.b, { x: 1, y: 2, width: 3, height: 4 });
  assert.deepEqual(out.b2, { x: 1, y: 2, width: 3, height: 4 });
  assert.match(out.id, /^rect\d+$/);
  assert.deepEqual(JSON.parse(JSON.stringify(queries[0])), { ids: [out.id] });
  assert.match(out.err, /no visual bounding box/);
  assert.match(out.err2, /no element with id 'missing'/);
});

test("size in user units", () => {
  assert.deepEqual(run(`svg.size()`), { width: 210, height: 297, viewBox: [0, 0, 210, 297] });
  load(`<svg xmlns="http://www.w3.org/2000/svg" width="2in" height="96pt"/>`);
  const s = run(`svg.size()`);
  assert.equal(s.width, 192);
  assert.equal(s.height, 128);
  assert.deepEqual(s.viewBox, [0, 0, 192, 128]);
  load(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="10 20 300 400" width="50%"/>`);
  assert.deepEqual(run(`svg.size()`), { width: 300, height: 400, viewBox: [10, 20, 300, 400] });
});

test("everything follows a rebound doc", () => {
  const out = run(`
    const before = svg.root.getAttribute('width');
    globalThis.doc = new __dom.DOMParser().parseFromString('<svg xmlns="http://www.w3.org/2000/svg" width="5"><circle id="only"/></svg>', 'image/svg+xml');
    ({before, after: svg.root.getAttribute('width'), found: svg.byId('only') !== null, gone: svg.byId('e1'), all: svg.$$('*').length,
      str: svg.toString(), el: svg.el('rect', {}).getAttribute('id')})`);
  assert.equal(out.before, "210mm");
  assert.equal(out.after, "5");
  assert.equal(out.found, true);
  assert.equal(out.gone, null);
  assert.equal(out.all, 2);
  assert.match(out.str, /<circle id="only"\s*\/>.*<\/svg>$/);
  assert.equal(out.el, "rect1");
});

test("query helpers and errors", () => {
  assert.equal(run(`svg.$('#e1').tagName`), "rect");
  assert.equal(run(`svg.$('#nope')`), null);
  assert.equal(run(`svg.$$('rect, g').length`), 2);
  assert.equal(run(`Array.isArray(svg.$$('rect'))`), true);
  assert.throws(() => run(`svg.el('')`), /non-empty/);
  assert.throws(() => run(`svg.el('rect', {}, 'missing')`), /no element with id 'missing'/);
  assert.throws(() => run(`svg.style('missing', {a: 1})`), /no element with id/);
});

test("prefixed root gets prefixed children", () => {
  load(`<svg:svg xmlns:svg="http://www.w3.org/2000/svg" width="5" height="5"/>`);
  const out = run(`svg.el('rect', {}); svg.toString()`);
  assert.match(out, /<svg:rect id="rect1"\s*\/>/);
});

test("xlink attributes declare their namespace", () => {
  const out = run(`svg.el('use', {'xlink:href': '#e1'}); svg.toString()`);
  assert.match(out, /xmlns:xlink="http:\/\/www\.w3\.org\/1999\/xlink"/);
  assert.match(out, /xlink:href="#e1"/);
});

test("many elements stay unique and fast enough", () => {
  const t = Date.now();
  const total = run(`
    for (let i = 0; i < 300; i++) svg.el('rect', {x: i});
    new Set(Array.from(doc.querySelectorAll('*')).map(e => e.getAttribute('id'))).size`);
  assert.equal(total, 303); // 300 new + g1 + e1 + the root without an id (null)
  assert.ok(Date.now() - t < 3000, "300 el() calls took " + (Date.now() - t) + " ms");
});

test("parent may be written as #id", () => {
  const out = run(`
    const r = svg.el('rect', {}, '#g1'); const t = svg.text('a', {}, '#g1'); const p = svg.path('M0 0', {}, '#g1');
    [r, t, p].map(e => e.parentNode.getAttribute('id'))`);
  assert.deepEqual(out, ["g1", "g1", "g1"]);
  assert.throws(() => run(`svg.text('a', {}, '#missing')`), /no element with id 'missing'/);
});

// Every character is half the font size wide; spaces at the ends take no room.
ctx.inkscape.text = {
  measure({ items }) {
    queries.push(items);
    return {
      items: items.map(({ text, attrs }) => {
        const m = /font-size:([\d.]+)px/.exec(attrs.style || "");
        const size = Number(m ? m[1] : attrs["font-size"] || 10);
        const n = [...text.trim()].length;
        return { x: 0, y: -size, width: n ? n * size / 2 + (Number(attrs["letter-spacing"]) || 0) * n : 0, height: size };
      }),
    };
  },
};

test("measure and wrap", () => {
  queries.length = 0;
  const out = run(`
    ({one: svg.measure('abcd', {'font-size': 10}), two: svg.measure(['a', ''], {x: 9, id: 'no', style: {'font-weight': 700}}),
      lines: svg.wrap('aaa bbb ccc\\n\\nsupercalifragilistic d', 40, {'font-size': 10}),
      cjk: svg.wrap('漢字漢字漢字漢字。漢', 40, {'font-size': 10})})`);
  assert.equal(out.one.width, 20);
  assert.equal(out.two[1].width, 0);
  assert.deepEqual(JSON.parse(JSON.stringify(queries[1][0].attrs)), { style: "font-weight:700" });
  assert.deepEqual(out.lines, ["aaa bbb", "ccc", "", "supercalifragilistic", "d"]);
  assert.ok(out.cjk.every((l) => [...l].length <= 8 && !l.startsWith("。")), out.cjk.join("|"));
  assert.equal(out.cjk.join(""), "漢字漢字漢字漢字。漢");
  assert.throws(() => run(`svg.wrap('a', 0)`), /positive/);
});

test("fit returns the largest size that fits", () => {
  const out = run(`
    ({plain: svg.fit('abcd', 100), spaced: svg.fit('abcd', 100, {'letter-spacing': 5, 'font-size': 3}),
      lines: svg.fit('ab\\nabcd', 100, {style: 'font-size:2px;fill:red'})})`);
  assert.equal(out.plain, 50);
  assert.equal(out.spaced, 40);
  assert.equal(out.lines, 50);
  assert.throws(() => run(`svg.fit('  ', 10)`), /blank/);
  assert.throws(() => run(`svg.fit('abcd', 10, {'letter-spacing': 5})`), /any font size/);
});

test("text with width or line_height writes tspan lines", () => {
  const out = run(`
    const t = svg.text('aaa bbb\\n\\nccc', {x: 5, y: 20, 'font-size': 10, width: 20, line_height: 1.5});
    const u = svg.text('a\\nb', {line_height: 1});
    ({w: t.getAttribute('width'), lh: t.getAttribute('line_height'),
      spans: Array.from(t.children).map(s => [s.getAttribute('x'), s.getAttribute('dy'), s.textContent]),
      u: Array.from(u.children).map(s => [s.getAttribute('x'), s.getAttribute('dy'), s.textContent])})`);
  assert.equal(out.w, null);
  assert.equal(out.lh, null);
  assert.deepEqual(out.spans, [["5", null, "aaa "], ["5", "1.5em", "bbb\n\n"], ["5", "3em", "ccc"]]);
  assert.deepEqual(out.u, [["0", null, "a\n"], ["0", "1em", "b"]]);
});

console.log(`prelude harness: ${n} groups ok`);
