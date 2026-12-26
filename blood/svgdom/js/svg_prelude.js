// The `svg` helper object for Inkscape sessions. Its API is in DESIGN.md §6.4.
// Called once per run with the run's inkscape.* functions and native helpers; returns `svg`.
Object.defineProperty(globalThis, '__svgdomPrelude', { value: function (INK, natives) {
  var SVG_NS = "http://www.w3.org/2000/svg";
  var KNOWN_NS = {
    xlink: "http://www.w3.org/1999/xlink",
    inkscape: "http://www.inkscape.org/namespaces/inkscape",
    sodipodi: "http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd",
  };
  var UNIT_PX = { "": 1, px: 1, mm: 96 / 25.4, cm: 96 / 2.54, q: 96 / 101.6, in: 96, pt: 96 / 72, pc: 16 };
  var counters = new WeakMap();

  var MAIN = globalThis.__svgdomMain;
  // Own keys in for-in order; the engine's for-in costs far more per loop than Object.keys.
  function keys(o) {
    return o === null || o === undefined ? [] : Object.keys(o);
  }
  function D() {
    return MAIN;
  }
  function root() {
    return D().documentElement;
  }
  function isElement(x) {
    return x && typeof x === "object" && x.nodeType === 1;
  }
  function resolve(x, what) {
    if (isElement(x)) return x;
    if (typeof x === "string") {
      var id = x.charAt(0) === "#" ? x.slice(1) : x;
      var e = byId(id);
      if (!e) throw new Error("svg: no element with id '" + id + "'");
      return e;
    }
    throw new Error("svg: " + (what || "expected an element or an id"));
  }
  // The tree keeps an index of every attached element's id, so a miss costs no scan.
  function byId(id) {
    return D().getElementById(String(id));
  }
  function idTaken(id) {
    return byId(id) !== null;
  }
  function uid(prefix) {
    prefix = prefix === undefined ? "e" : String(prefix);
    var d = D();
    var byPrefix = counters.get(d);
    if (!byPrefix) counters.set(d, (byPrefix = {}));
    var n = byPrefix[prefix] || 0;
    var id;
    do {
      n++;
      id = prefix + n;
    } while (idTaken(id));
    byPrefix[prefix] = n;
    return id;
  }
  function ensureNs(prefix) {
    var r = root();
    var attr = "xmlns:" + prefix;
    if (KNOWN_NS[prefix] && !r.hasAttribute(attr)) r.setAttribute(attr, KNOWN_NS[prefix]);
  }
  function qname(tag) {
    var p = root().tagName.indexOf(":");
    return p > 0 && tag.indexOf(":") < 0 ? root().tagName.slice(0, p) + ":" + tag : tag;
  }

  // ---- style attribute

  function parseStyle(text) {
    var out = [];
    var cur = "";
    var depth = 0;
    var quote = "";
    for (var i = 0; i < text.length; i++) {
      var c = text[i];
      if (quote) {
        if (c === quote) quote = "";
      } else if (c === '"' || c === "'") quote = c;
      else if (c === "(") depth++;
      else if (c === ")") depth = Math.max(0, depth - 1);
      else if (c === ";" && depth === 0) {
        push(cur);
        cur = "";
        continue;
      }
      cur += c;
    }
    push(cur);
    return out;
    function push(decl) {
      var k = decl.indexOf(":");
      if (k < 0) return;
      var name = decl.slice(0, k).trim();
      if (name) out.push([name, decl.slice(k + 1).trim()]);
    }
  }
  function style(el, props) {
    el = resolve(el);
    var decls = parseStyle(el.getAttribute("style") || "");
    var names = keys(props);
    for (var n = 0; n < names.length; n++) {
      var name = names[n];
      var value = props[name];
      var at = -1;
      for (var i = 0; i < decls.length; i++) if (decls[i][0] === name) at = i;
      if (value === null || value === undefined) {
        if (at >= 0) decls = decls.filter(function (d) { return d[0] !== name; });
      } else if (at >= 0) decls[at][1] = String(value);
      else decls.push([name, String(value)]);
    }
    if (decls.length) el.setAttribute("style", decls.map(function (d) { return d[0] + ":" + d[1]; }).join(";"));
    else el.removeAttribute("style");
    return el;
  }

  // ---- creation

  // linkedom puts a newly set attribute first, so set them back to front to keep the given order.
  function setAttrs(e, entries) {
    for (var i = entries.length - 1; i >= 0; i--) {
      var k = entries[i][0];
      var colon = k.indexOf(":");
      if (colon > 0) ensureNs(k.slice(0, colon));
      e.setAttribute(k, entries[i][1]);
    }
  }
  function styleText(props) {
    var out = [];
    var names = keys(props);
    for (var n = 0; n < names.length; n++) {
      var name = names[n];
      if (props[name] === null || props[name] === undefined) continue;
      out.push(name + ":" + props[name]);
    }
    return out.join(";");
  }
  function el(tag, attrs, parent) {
    if (typeof tag !== "string" || !tag) throw new Error("svg.el: tag must be a non-empty string");
    attrs = attrs || {};
    var p = parent === undefined || parent === null ? root() : resolve(parent, "parent must be an element or an id");
    var entries = [];
    var hasId = false;
    var ks = keys(attrs);
    for (var j = 0; j < ks.length; j++) {
      var k = ks[j];
      var v = attrs[k];
      if (v === null || v === undefined) continue;
      if (k === "style" && typeof v === "object") {
        v = styleText(v);
        if (!v) continue;
      }
      if (k === "id") {
        hasId = true;
        // A second element with the same id silently captures url(#id) and href="#id" references.
        if (idTaken(String(v))) {
          throw new Error("svg.el: id '" + v + "' is already used by another element; pick a new id (svg.uid('" +
            v + "') gives a free one) or reuse the existing element with svg.byId");
        }
      }
      entries.push([k, String(v)]);
    }
    if (!hasId) entries.unshift(["id", uid(tag)]);
    var e = D().createElementNS(SVG_NS, qname(tag));
    setAttrs(e, entries);
    p.appendChild(e);
    return e;
  }
  var RUN_KEYS = ("fill fill-opacity stroke stroke-width stroke-opacity stroke-linejoin stroke-dasharray paint-order opacity " +
    "font-family font-size font-weight font-style font-variant font-stretch letter-spacing word-spacing text-decoration " +
    "baseline-shift visibility lang xml:lang class style").split(" ");
  // A list of strings and {text, ...attributes}, checked: [{text, attrs: [[name, value]], own: the run for measuring}].
  function runsOf(list, what) {
    if (!list.length) throw new Error(what + ": the list is empty; give strings and {text: \"...\", fill: ...}");
    var out = [];
    for (var i = 0; i < list.length; i++) {
      var r = list[i], at = what + ": run " + (i + 1);
      if (typeof r === "string") {
        out.push({ text: r, attrs: [], own: {} });
        continue;
      }
      if (!r || typeof r !== "object" || typeof r.text !== "string") {
        throw new Error(at + " has no text; give a string or {text: \"...\", fill: ...}");
      }
      var own = {};
      keys(r).forEach(function (k) {
        if (k === "text" || !given(r[k])) return;
        if (k === "id") throw new Error(at + ": a run takes no id, as it can become several <tspan>s; use class");
        if (RUN_KEYS.indexOf(k) < 0) {
          throw new Error(at + ": unknown '" + k + "'; a run takes text, " + RUN_KEYS.join(", ") + " (other CSS goes in style)");
        }
        if (typeof r[k] === "object" && (k !== "style" || Array.isArray(r[k]))) {
          throw new Error(at + ": '" + k + "' must be a string or a number");
        }
        own[k] = k === "style" && typeof r[k] === "object" ? styleText(r[k]) : String(r[k]);
      });
      out.push({ text: r.text, attrs: keys(own).map(function (k) { return [k, own[k]]; }), own: own });
    }
    if (list.length > 1 && list.every(function (r) { return typeof r === "string"; })) {
      throw new Error(what + ": a list of strings only; for lines join them with \"\\n\" into one string, " +
        "for mixed styles give a part as {text: \"...\", fill: ...}");
    }
    return out;
  }
  // The text of the runs as paragraphs {s, of}: `of` has the run of each character. Spaces collapse across runs.
  function paragraphs(runs, keep) {
    var out = [{ s: "", of: [] }];
    runs.forEach(function (run, r) {
      undrawn(run.text).split("").forEach(function (c) {
        var p = out[out.length - 1];
        if (c === "\n") return out.push({ s: "", of: [] });
        if (!keep && /[ \t\r\f\v]/.test(c)) {
          if (!p.s || p.s.slice(-1) === " ") return;
          c = " ";
        }
        p.s += c;
        p.of.push(r);
      });
    });
    if (!keep) out.forEach(function (p) { p.s = p.s.replace(/ $/, ""); });
    return out;
  }
  // Part of a paragraph as text that can be compared: JSON of [run, characters].
  function slice(p, from, to, end) {
    var out = [];
    for (var i = from; i < to; i++) {
      if (i === from || p.of[i] !== p.of[i - 1]) out.push([p.of[i], ""]);
      out[out.length - 1][1] += p.s[i];
    }
    if (end) out[out.length - 1][1] += end;
    return JSON.stringify(out);
  }
  function plain(line) {
    return JSON.parse(line).map(function (part) { return part[1]; }).join("");
  }
  function fontSize(entries) {
    var v = null;
    entries.forEach(function (a) {
      if (a[0] === "font-size" && v === null && given(a[1])) v = String(a[1]);
      if (a[0] === "style") parseStyle(typeof a[1] === "object" ? styleText(a[1]) : String(a[1])).forEach(function (d) {
        var f = d[0] === "font" && /(?:^|\s)([\d.]+(?:[a-z]+|%))/i.exec(d[1]);
        if (d[0] === "font-size" || f) v = f ? f[1] : d[1];
      });
    });
    return v;
  }
  // The font size `entries` give, as a multiple of the size of `e`.
  function times(entries, e) {
    var size = null;
    for (var n = e; isElement(n) && !size; n = n.parentNode) {
      size = fontSize([["font-size", n.getAttribute("font-size")], ["style", n.getAttribute("style") || ""]]);
    }
    var base = length(size || "16"), v = fontSize(entries), rel = /^([\d.]+)(em|%)$/.exec(v || ""), px = length(v);
    if (/var\(/i.test(v) || (px && !rel && /var\(/i.test(size))) {
      var on = { style: (e.getAttribute("style") || "") + ";font-size:" + (size || "inherit") };
      if (e.getAttribute("class")) on["class"] = e.getAttribute("class");
      var h = measureItems([{ "font-size": v }, {}].map(function (a) {
        return { runs: [Object.assign({ text: "H" }, a)], attrs: on, parent: parentPath(e.parentNode) };
      }));
      return h[1].height > 0 ? +(h[0].height / h[1].height).toFixed(4) : 1;
    }
    return rel ? rel[1] / (rel[2] === "%" ? 100 : 1) : px && base && base.px > 0 ? px.px / base.px : 1;
  }
  function largest(line, runs, e) {
    return JSON.parse(line).reduce(function (most, part) {
      return Math.max(most, times(runs[part[0]].attrs, e));
    }, 1);
  }
  function unwrapped(runs, keep) {
    return paragraphs(runs, keep).map(function (l) {
      return { text: l.s && slice(l, 0, l.s.length), end: "\n" };
    });
  }
  // With `width` (user units) or `line_height` (multiples of the font size) the text is set as
  // one tspan per line; so is a list of runs, each run in a tspan of its own.
  function text(content, attrs, parent) {
    if (attrs && given(attrs.hyphenate) && !given(attrs.width)) throw new Error("svg.text: hyphenate needs width; without it no line is broken");
    if (attrs && given(attrs.replace)) return relay(content, attrs, parent);
    var runs = Array.isArray(content) ? runsOf(content, "svg.text") : null;
    var own = without(attrs, ["width", "line_height", "hyphenate"]);
    var width = attrs && attrs.width, lh = attrs && attrs.line_height;
    var p = given(parent) ? resolve(parent, "parent must be an element or an id") : null;
    var e = el("text", own, p);
    if (!runs && !given(width) && !given(lh)) {
      e.textContent = String(content);
      return e;
    }
    var keep = own["xml:space"] === "preserve";
    var lines;
    try {
      lines = given(width)
        ? wrapLines(content, width, own, p, runs, attrs.hyphenate)
        : runs ? unwrapped(runs, keep)
        : String(content).split("\n").map(function (l) {
            return { text: keep ? l : collapse(l), end: "\n" };
          });
    } catch (err) {
      e.remove();
      throw err;
    }
    return setLines(e, lines, runs, { n: given(lh) ? Number(lh) : 1.25, unit: "em" }, null);
  }
  // `gap` is the line height, `lead` the dy of the first line.
  function setLines(e, lines, runs, gap, lead) {
    var x = e.getAttribute("x") || "0";
    var skipped = 0, last = null;
    for (var i = 0; i < lines.length; i++) {
      // SVG drops the dy of an empty tspan, so blank lines add to the next one.
      if (lines[i].text === "") {
        skipped++;
        if (last) last.end += "\n";
        continue;
      }
      var span = D().createElementNS(SVG_NS, qname("tspan"));
      var step = runs ? largest(lines[i].text, runs, e) : 1;
      var dy = ((last ? step : 0) + skipped) * gap.n;
      if (dy) dy = +dy.toFixed(4) + gap.unit;
      else if (!last) dy = lead;
      setAttrs(span, dy ? [["x", x], ["dy", dy]] : [["x", x]]);
      if (runs) fill(span, lines[i].text, runs);
      else span.textContent = lines[i].text;
      if (last) separate(e, last);
      e.appendChild(span);
      last = { span: span, end: lines[i].end };
      skipped = 0;
    }
    // Inkscape drops a space at the edge of a tspan otherwise.
    if (runs) e.setAttribute("xml:space", "preserve");
    return e;
  }
  var GAP = "font-size:0;letter-spacing:0;word-spacing:0";
  function fill(span, line, runs) {
    JSON.parse(line).forEach(function (part) {
      var run = runs[part[0]], t = D().createTextNode(part[1]);
      if (!run.attrs.length) return span.appendChild(t);
      var s = D().createElementNS(SVG_NS, qname("tspan"));
      setAttrs(s, run.attrs);
      s.appendChild(t);
      span.appendChild(s);
    });
  }
  // What stood between two lines goes, at no size, after the first: textContent keeps the words
  // apart, and each line is shaped on its own (Arabic would join across the break).
  function separate(e, line) {
    if (!line.end) return;
    var gap = D().createElementNS(SVG_NS, qname("tspan"));
    setAttrs(gap, [["style", GAP]]);
    gap.textContent = line.end;
    line.span.appendChild(gap);
    e.setAttribute("xml:space", "preserve");
  }

  // ---- reading text back

  // The same of a text sumi made of a PDF's: its letters stand where the PDF has them, and each line's first part is marked. Null when it was
  // changed since: then it is read as any other.
  function readPdf(e, no) {
    if (!e.childNodes.length || !e.childNodes.every(function (s) { return s.localName === "tspan" && given(s.getAttribute("y")) && !s.querySelector("*"); })) return null;
    var lines = [], list = [], size = parseFloat(e.style.getPropertyValue("font-size")), step = 0;
    e.childNodes.forEach(function (s) {
      var own = {}, y = parseFloat(s.getAttribute("y")), line = lines[lines.length - 1], em = parseFloat(s.getAttribute("font-size")) || size;
      // The first part of a line may be gone.
      if (!line || s.getAttribute("data-sumi") === "line" || y - line.y > 0.5 * Math.max(em, size)) lines.push(line = { y: y, parts: [] });
      if (line.y - y > 0.5 * Math.max(em, size)) moved();
      RUN_KEYS.forEach(function (k) { if (given(s.getAttribute(k))) own[k] = s.getAttribute(k); });
      if (given(s.getAttribute("data-spacing"))) own["letter-spacing"] = s.getAttribute("data-spacing");
      if (Math.abs(line.y - y) > 0.02 * em) own["baseline-shift"] = +((line.y - y) / em).toFixed(3) + "em";
      line.parts.push({ t: s.textContent, own: own });
    });
    // sumi writes lines at least half the font size apart.
    function moved() { no("its lines no longer stand clearly one below the other"); }
    function put(t, own) {
      var was = list[list.length - 1], same = was && JSON.stringify(was.own) === JSON.stringify(own);
      if (same) was.t += t; else list.push({ t: t, own: own });
    }
    lines.forEach(function (l, i) {
      var down = i && l.y - lines[i - 1].y;
      if (i && !(down >= 0.3 * size)) moved();
      step = step ? Math.min(step, down) : down;
    });
    lines.forEach(function (l, i) {
      if (i) put("\n".repeat(Math.round((l.y - lines[i - 1].y) / step)), list[list.length - 1].own);
      l.parts.forEach(function (p) { put(p.t, p.own); });
    });
    return {
      runs: list.map(function (r) { return keys(r.own).length ? Object.assign({ text: r.t }, r.own) : r.t; }),
      no: no, broken: false, x: e.getAttribute("x"), ids: [], even: true, lead: null, keep: / {2}/.test(e.textContent),
      gap: { n: step ? +(step / size).toFixed(3) : 1.25, unit: "em" },
    };
  }

  // The runs of a <text>, and how its lines are set; throws for what a list of runs cannot say.
  function readText(e, what) {
    function no(why) {
      throw new Error(what + ": " + why + "; edit its <tspan>s through the DOM");
    }
    if (e.localName !== "text") no("'" + e.id + "' is a <" + e.localName + ">, not a <text>");
    var pdf = e.getAttribute("data-sumi") === "pdf" && readPdf(e, no);
    if (pdf) return pdf;
    var decls = {}, x = e.getAttribute("x"), ids = [], lines = [{ parts: [] }], gaps = false, broken = false;
    e.attributes.forEach(function (a) { decls[a.name] = a.value; });
    parseStyle(decls.style || "").forEach(function (d) { decls[d[0]] = d[1]; });
    ["dx", "rotate", "textLength"].forEach(function (k) { if (given(decls[k])) no("it has '" + k + "'"); });
    ["x", "y", "dy"].forEach(function (k) {
      if (/\S[\s,]+\S/.test(decls[k] || "")) no("its '" + k + "' places single letters");
    });
    ["shape-inside", "inline-size"].forEach(function (k) {
      if (given(decls[k]) && !/^(none|auto)$/.test(decls[k])) no("Inkscape flows it (" + k + ")");
    });
    if (/^(vertical|tb|sideways)/.test(decls["writing-mode"] || "")) no("it runs vertically");
    for (var n = e, keep = null; isElement(n) && keep === null; n = n.parentNode) keep = n.getAttribute("xml:space");
    keep = keep === "preserve" || /^(pre|break)/.test(decls["white-space"] || "");
    function add(t, own) {
      if (/^(pre|break)/.test(decls["white-space"] || "") && /\n/.test(t)) no("white-space breaks its lines");
      lines[lines.length - 1].parts.push({ text: t, own: own });
    }
    function span(s, line) {
      if (s.getAttribute("style") === GAP) {
        lines[lines.length - 1].end = s.textContent;
        gaps = true;
        return;
      }
      var own = {}, at = s.getAttribute("x"), dy = s.getAttribute("dy");
      s.attributes.forEach(function (a) {
        if (a.name === "id") ids.push(a.value);
        else if (RUN_KEYS.indexOf(a.name) >= 0) own[a.name] = a.value;
        else if (a.name === "y" && lines.length === 1 && !lines[0].parts.length && a.value === decls.y) return;
        else if (["x", "dy", "sodipodi:role", "xml:space"].indexOf(a.name) < 0) no("a part has its own '" + a.name + "'");
      });
      if (given(at)) {
        if (line || (given(x) && at !== x)) no("a part has its own 'x'");
        x = at;
        var first = !lines.some(function (l) { return l.parts.some(function (p) { return p.text.trim(); }); });
        if (!first && !given(dy)) no("two lines start at one place");
        var d = /^\s*([-+]?[\d.]+)([a-z]*)\s*$/i.exec(dy || "0");
        if (!d) no("a line has dy=\"" + dy + "\"");
        // An em is one of the line's own size.
        var len = { n: d[1] * (d[2] === "em" ? times([["font-size", own["font-size"]], ["style", own.style || ""]], e) : 1), unit: d[2] };
        if (first) lines = [{ parts: [], dy: len }];
        else lines.push({ parts: [], dy: len });
      } else if (given(dy)) no("a part has its own 'dy' (baseline-shift raises a run)");
      s.childNodes.forEach(function (c) {
        if (c.nodeType === 3 || c.nodeType === 4) add(c.data, own);
        else if (c.nodeType === 1 && c.localName !== "tspan") no("a part holds a <" + c.localName + ">");
        else if (c.nodeType === 1) {
          if (keys(own).length && c.getAttribute("style") !== GAP) no("a styled part holds another <tspan>");
          span(c, true);
        }
      });
    }
    e.childNodes.forEach(function (c) {
      if (c.nodeType === 3 || c.nodeType === 4) {
        if (c.data.trim() || !keep || !e.querySelector("tspan[x]")) add(c.data, {});
      } else if (c.nodeType === 1 && c.localName === "tspan") span(c, false);
      else if (c.nodeType === 1 && !KEPT.test(c.localName)) no("it holds a <" + c.localName + ">");
    });
    var list = [], gap = null, even = true, before = "";
    function put(t, own) {
      var was = list[list.length - 1], k = JSON.stringify(own);
      if (was && was.k === k) was.t += t;
      else if (t) list.push({ t: t, own: own, k: k });
    }
    lines.forEach(function (l, i) {
      var raw = l.parts.map(function (p) { return p.text; }).join("").trim();
      if (!keep && /[^\s]\n[^\s]/.test(raw)) broken = true;
      l.parts.forEach(function (p) { p.text = p.text.replace(/[\t\r\n\f]/g, " "); });
      var q = paragraphs(l.parts, keep)[0], s = q.s;
      l.parts = JSON.parse(slice(q, 0, s.length)).map(function (p) { return { t: p[1], own: l.parts[p[0]].own }; });
      if (i) {
        var last = lines[i - 1], sep = last.end;
        // sumi writes no gap where nothing stood between two lines; by hand a new line is meant.
        if (!given(sep)) sep = gaps || /[\u00ad\u200b]$/.test(before) || (CJK.test(before.slice(-1)) && CJK.test(s[0] || "")) ? "" : "\n";
        put(sep, list.length && l.parts.length && list[list.length - 1].k === JSON.stringify(l.parts[0].own) ? l.parts[0].own : {});
        var most = l.parts.reduce(function (m, p) { return Math.max(m, times([["font-size", p.own["font-size"]], ["style", p.own.style || ""]], e)); }, 1);
        var g = l.dy.n / (most + Math.max(0, sep.split("\n").length - 2));
        g = Math.abs(g - +g.toFixed(3)) < 1e-4 ? +g.toFixed(3) : g;
        if (!gap) gap = { n: g, unit: l.dy.unit };
        else if (gap.unit !== l.dy.unit || Math.abs(gap.n - g) > 0.003 * Math.abs(gap.n)) even = false;
      }
      l.parts.forEach(function (p) { put(p.t, p.own); });
      before = raw.slice(-2) === SOFT + HYPHEN || raw.slice(-4) === SOFT + MINUS ? SOFT : s;
    });
    var lead = lines[0].dy;
    return {
      runs: list.length ? list.map(function (r) {
        return keys(r.own).length ? Object.assign({ text: r.t }, r.own) : r.t;
      }) : [""],
      no: no, broken: broken, x: x, ids: ids, even: even, gap: gap || { n: 1.25, unit: "em" }, lead: lead && lead.n ? lead.n + lead.unit : null,
      keep: keep && / {2}|^ | $/m.test(list.map(function (r) { return r.t; }).join("")),
    };
  }
  var KEPT = /^(title|desc|metadata|set|animate\w*)$/, CJK = /[\u2e80-\ud7ff\uf900-\ufaff\uff00-\uffef\ud840-\udfff]/;
  // Set `content` in the <text> attrs.replace: all else on it and in it stays, other attrs are set on it.
  function relay(content, attrs, parent) {
    var e = resolve(attrs.replace), old = readText(e, "svg.text: replace"), now = {}, st = {};
    var more = without(attrs, ["replace", "width", "line_height", "hyphenate"]), wide = given(attrs.width);
    if (given(more.id) || given(parent)) old.no("it keeps its id and parent, so give neither");
    if (!old.even && !given(attrs.line_height)) old.no("its lines are unevenly spaced: give line_height");
    if (old.keep && wide) old.no("it has several spaces in a row, which width would merge");
    var css = D().querySelectorAll("style").map(function (c) { return c.textContent; }).join("\n");
    if (/(^|[^\w.#-])tspan(?![\w.#-])/.test(css)) old.no("a stylesheet rule for every tspan would reach its lines");
    if (wide && names(css, e.id)) old.no("a stylesheet rule for #" + e.id + " is not seen when measuring: use a class");
    var all = old.ids.length ? root().outerHTML : "";
    old.ids.forEach(function (id) { if (names(all, id)) old.no("#" + id + " in it is used elsewhere, and parts keep no id"); });
    var runs = runsOf(Array.isArray(content) ? content : [String(content)], "svg.text");
    e.attributes.forEach(function (a) { now[a.name] = a.value; });
    parseStyle(now.style || "").forEach(function (d) { st[d[0]] = d[1]; });
    if (given(now["data-spacing"])) { st["letter-spacing"] = now["data-spacing"]; now.style = styleText(st); }
    ["data-sumi", "data-spacing"].forEach(function (k) { delete now[k]; e.removeAttribute(k); });
    keys(more).forEach(function (k) {
      if (!given(more[k])) return;
      var v = k === "style" && typeof more[k] === "object" ? styleText(more[k]) : String(more[k]);
      if (k === "style") parseStyle(v).forEach(function (d) { st[d[0]] = d[1]; });
      else if (given(st[k])) st[k] = v;
      else now[k] = v;
      if (k === "style" || given(st[k])) now.style = styleText(st);
    });
    var seen = without(now, keys(now).filter(function (k) { return !/^(class|style|direction|unicode-bidi|(xml:)?lang|(font|text|letter|word|stroke)\b.*)$/.test(k); }));
    var lines = wide ? wrapLines(content, attrs.width, seen, e.parentNode, runs, attrs.hyphenate) : unwrapped(runs, old.keep);
    if (!given(now.x) && old.x) now.x = old.x;
    e.childNodes.forEach(function (c) { if (c.nodeType !== 1 || c.localName === "tspan") c.remove(); });
    setAttrs(e, keys(now).filter(function (k) { return e.getAttribute(k) !== now[k]; }).map(function (k) { return [k, now[k]]; }));
    return setLines(e, lines, runs, given(attrs.line_height) ? { n: Number(attrs.line_height), unit: "em" } : old.gap, old.lead);
  }
  function names(text, id) {
    return !!id && new RegExp("#" + id.replace(/[^\w]/g, "\\$&") + "(?![\\w-])").test(text);
  }

  // ---- measuring text

  function given(v) {
    return v !== undefined && v !== null;
  }
  function without(o, drop) {
    var out = {};
    var ks = keys(o);
    for (var j = 0; j < ks.length; j++) if (drop.indexOf(ks[j]) < 0) out[ks[j]] = o[ks[j]];
    return out;
  }
  function measureAttrs(attrs) {
    var out = {};
    var a = without(attrs, ["id", "x", "y", "width", "line_height", "hyphenate"]);
    var ks = keys(a);
    for (var j = 0; j < ks.length; j++) {
      var k = ks[j];
      if (!given(a[k])) continue;
      var v = k === "style" && typeof a[k] === "object" ? styleText(a[k]) : String(a[k]);
      if (v !== "" || k !== "style") out[k] = v;
    }
    return out;
  }
  // Element-child indexes from the root: names an element without giving it an id.
  function indexPath(e) {
    var out = [];
    for (var n = e; n !== root(); n = n.parentNode) {
      if (!n || !n.parentNode) throw new Error("svg.measure: the element is not in the document");
      var i = 0;
      for (var s = n.previousSibling; s; s = s.previousSibling) if (s.nodeType === 1) i++;
      out.unshift(i);
    }
    return out;
  }
  function parentPath(parent) {
    if (!given(parent)) return null;
    var p = resolve(parent, "parent must be an element or an id");
    return p === root() ? null : indexPath(p);
  }
  function measureItems(items) {
    if (!items.length) return [];
    var r = INK.text.measure({ items: items });
    (r.warnings || []).forEach(warn);
    r.items.minus = r.minus || [];
    return r.items;
  }
  function warn(w) {
    natives.warn(w);
  }
  function measureStrings(list, attrs, path) {
    var shared = measureAttrs(attrs);
    return measureItems(list.map(function (t) {
      var item = { text: String(t), attrs: shared };
      if (path) item.parent = path;
      return item;
    }));
  }
  // An element, or a lone "#id" of one (with attrs or a parent, the string is text).
  function asElement(x, attrs, parent) {
    if (isElement(x)) return x;
    if (typeof x !== "string" || given(attrs) || given(parent) || !/^#[^\s#]+$/.test(x)) return null;
    var e = byId(x.slice(1));
    if (!e) {
      warn({ code: "measured_as_text", ids: [], message: "no element has the id in '" + x +
        "', so the string itself was measured" });
    }
    return e;
  }
  function measure(what, attrs, parent) {
    var list = Array.isArray(what) ? what : [what];
    var path = parentPath(parent);
    var shared = measureAttrs(attrs);
    var out = measureItems(list.map(function (t) {
      var e = asElement(t, attrs, parent);
      if (e) return { element: indexPath(e) };
      var list = t && typeof t === "object" && t.runs;
      if (t && typeof t === "object" && !list) throw new Error("svg.measure: one text with mixed styles is {runs: [...]}; a plain list is several texts");
      var item = list ? { runs: runsOf(list, "svg.measure").map(function (r) { return r.attrs.length ? Object.assign({ text: r.text }, r.own) : r.text; }), attrs: shared }
        : { text: String(t), attrs: shared };
      if (path) item.parent = path;
      return item;
    }));
    return Array.isArray(what) ? out : out[0];
  }

  // Drawn at a line end after a soft hyphen of the text; after two, neither is of the text. Two more stand before the "-" of
  // a font without U+2010, so that no "-" of the text is taken for a drawn one.
  var SOFT = "\u00ad", HYPHEN = "\u2010", MINUS = SOFT + SOFT + "-";
  function undrawn(s) {
    return [MINUS, HYPHEN].reduce(function (t, h) { return t.split(SOFT + SOFT + h).join("").split(SOFT + h).join(SOFT); }, s);
  }
  // Line-break models missing for these scripts.
  var UNBROKEN = /[\u1950-\u19df\u1a20-\u1aaf\uaa80-\uaadf]|\ud805[\udf00-\udf4f]/;
  function collapse(s) {
    return s.replace(/[ \t\r\f\v]+/g, " ").replace(/^ | $/g, "");
  }
  function pieces(s) {
    return natives.lineBreaks(s);
  }
  // The patterns know composed letters only.
  function hyphenate(s, lang) {
    return natives.hyphenate(String(s).normalize("NFC"), String(lang));
  }
  // Break opportunities of one paragraph; `glue` is what joins a unit to the one before, `soft` a break
  // that only `lang` allows.
  function units(s, lang) {
    var out = [], glue = " ", at = 0;
    pieces(given(lang) ? natives.hyphenate(s, String(lang)) : s).forEach(function (piece) {
      var t = piece.replace(/ +$/, ""), n = piece.length;
      var soft = t.charAt(t.length - 1) === SOFT && s.charAt(at + n - 1) !== SOFT;
      if (soft) { t = t.slice(0, -1); n--; }
      if (t) out.push({ t: t, glue: glue, soft: soft, from: at, to: at + t.length });
      glue = t.length === n ? "" : " ";
      at += n;
    });
    return out;
  }
  function join(u, from, to) {
    var s = u[from].t;
    for (var i = from + 1; i < to; i++) s += u[i].glue + u[i].t;
    // A soft hyphen is drawn only where the line ends at it.
    if (to < u.length && u[to - 1].soft) s += SOFT + SOFT;
    if (to < u.length && s.charAt(s.length - 1) === SOFT) s += u[to - 1].hyphen;
    return s;
  }
  // The same for a paragraph of runs, where `t` and joined lines are slices.
  function runUnits(p, lang) {
    return units(p.s, lang).map(function (w) {
      return Object.assign(w, { t: slice(p, w.from, w.to), p: p });
    });
  }
  function runJoin(u, from, to) {
    var last = u[to - 1], p = u[from].p;
    return slice(p, u[from].from, last.to, to >= u.length ? "" : last.soft ? SOFT + SOFT + last.hyphen : p.s[last.to - 1] === SOFT ? last.hyphen : "");
  }
  function measureRuns(list, runs, attrs, path) {
    var shared = measureAttrs(attrs);
    return measureItems(list.map(function (line) {
      var item = { attrs: shared, runs: JSON.parse(line).map(function (part) {
        var run = runs[part[0]], o = without(run.own, []);
        o.text = part[1];
        return run.attrs.length ? o : part[1];
      }) };
      if (path) item.parent = path;
      return item;
    }));
  }
  // `width` is in the text's own units, like its x and font-size.
  function unturned(attrs) {
    var a = without(attrs, ["transform"]), style = a.style && typeof a.style === "object" ? styleText(a.style) : String(a.style || "");
    var css = style + D().querySelectorAll("style").map(function (c) { return c.textContent; }).join();
    if (/transform|translate|rotate|scale/i.test(css)) a.style = style + ";transform:none!important;translate:none!important;rotate:none!important;scale:none!important";
    return a;
  }
  // Greedy wrapping. Line ends are first estimated from the unit widths, then every line and
  // "line plus one more" is measured for real until both agree; a unit wider than `width` gets
  // a line of its own.
  function wrapLines(content, width, attrs, parent, runs, lang) {
    if (!(Number(width) > 0)) throw new Error("svg.wrap: width must be a positive number");
    width = Number(width);
    attrs = unturned(attrs);
    var path = parentPath(parent);
    var joined = runs ? runJoin : join;
    function sizesOf(list) {
      return runs ? measureRuns(list, runs, attrs, path) : measureStrings(list, attrs, path);
    }
    // Text read back from an earlier wrap has the drawn hyphens in it.
    content = undrawn(runs ? runs.map(function (r) { return r.text; }).join("") : String(content));
    if (given(lang)) {
      content = content.normalize("NFC");
      runs = runs && runs.map(function (r) { return Object.assign({}, r, { text: r.text.normalize("NFC") }); });
    }
    if (UNBROKEN.test(content)) {
      warn({ code: "wrap_unsupported_script", ids: [], message: "svg.wrap has no word-break model for " +
        "this script (Tai Le, New Tai Lue, Tai Tham, Tai Viet, Ahom): check the lines, or break them with \\n" });
    }
    var paras = runs ? paragraphs(runs).map(function (p) { return runUnits(p, lang); })
      : content.split("\n").map(function (p) { return units(collapse(p), lang); });
    var words = [];
    paras.forEach(function (u) {
      u.forEach(function (w) {
        words.push(!w.soft ? w.t : runs ? slice(w.p, w.from, w.to, SOFT) : w.t + SOFT);
      });
    });
    var sizes = sizesOf(words.concat(runs ? ['[[0,"n n"]]', '[[0,"nn"]]'] : ["n n", "nn"]));
    var space = sizes[words.length].width - sizes[words.length + 1].width;
    function estimate(u, w, from) {
      var ends = [];
      for (var i = from; i < u.length; ) {
        var sum = w[i], j = i + 1;
        while (j < u.length && sum + (u[j].glue ? space : 0) + w[j] <= width) {
          sum += (u[j].glue ? space : 0) + w[j];
          j++;
        }
        ends.push(j);
        i = j;
      }
      return ends;
    }
    var at = 0;
    var state = paras.map(function (u) {
      var w = u.map(function (word) {
        word.hyphen = sizes.minus.indexOf(at) >= 0 ? MINUS : HYPHEN;
        return sizes[at++].width;
      });
      return { u: u, w: w, ends: estimate(u, w, 0), done: 0 };
    });
    var known = new Map();
    function need(list, s) {
      if (!known.has(s)) {
        known.set(s, null);
        list.push(s);
      }
    }
    for (;;) {
      var ask = [];
      state.forEach(function (p) {
        for (var k = p.done, i = k ? p.ends[k - 1] : 0; k < p.ends.length; i = p.ends[k++]) {
          need(ask, joined(p.u, i, p.ends[k]));
          if (p.ends[k] < p.u.length) need(ask, joined(p.u, i, p.ends[k] + 1));
        }
      });
      var got = sizesOf(ask);
      ask.forEach(function (s, n) {
        known.set(s, got[n].width);
      });
      var changed = false;
      state.forEach(function (p) {
        var i = p.done ? p.ends[p.done - 1] : 0;
        while (p.done < p.ends.length) {
          var end = p.ends[p.done];
          if (end - i > 1 && known.get(joined(p.u, i, end)) > width) end--;
          else if (end < p.u.length && known.get(joined(p.u, i, end + 1)) <= width) end++;
          else {
            p.done++;
            i = end;
            continue;
          }
          // This line moved: estimate the later ones again and re-measure.
          p.ends = p.ends.slice(0, p.done).concat(end, estimate(p.u, p.w, end));
          changed = true;
          break;
        }
      });
      if (!changed) break;
    }
    var lines = [], wide = [];
    state.forEach(function (p) {
      if (!p.u.length) lines.push({ text: "", end: "\n" });
      for (var k = 0, i = 0; k < p.ends.length; i = p.ends[k++]) {
        var end = p.ends[k], line = joined(p.u, i, end);
        lines.push({ text: line, end: end < p.u.length ? p.u[end].glue : "\n" });
        if (known.has(line) ? known.get(line) > width : p.w[i] > width) wide.push(line);
      }
    });
    if (wide.length) {
      warn({ code: "wrap_overflow", ids: [], message: wide.length + " line(s) are wider than " + width +
        " because they have no break point, e.g. '" + (runs ? plain(wide[0]) : wide[0]).slice(0, 40) + "'" });
    }
    return lines;
  }
  function wrap(content, width, attrs, parent) {
    var runs = Array.isArray(content) ? runsOf(content, "svg.wrap") : null;
    return wrapLines(content, width, attrs, parent, runs, attrs && attrs.hyphenate).map(function (l) {
      return !runs ? l.text : !l.text ? [""] : JSON.parse(l.text).map(function (p) {
        return runs[p[0]].attrs.length ? Object.assign({ text: p[1] }, runs[p[0]].own) : p[1];
      });
    });
  }

  // Width grows linearly with the font size (letter-spacing in absolute units is the offset).
  function fit(content, width, attrs, parent) {
    if (!(Number(width) > 0)) throw new Error("svg.fit: width must be a positive number");
    if (attrs && given(attrs.hyphenate)) throw new Error("svg.fit: hyphenate has no effect, as svg.fit breaks no lines; use it in svg.text or svg.wrap with a width");
    var runs = Array.isArray(content) ? runsOf(content, "svg.fit") : null;
    var lines = runs ? unwrapped(runs).map(function (l) { return l.text; }).filter(Boolean)
      : String(content).split("\n").filter(function (l) {
          return l.trim() !== "";
        });
    function sizesAt(size) {
      return runs ? measureRuns(lines, runs, at(size), path) : measureStrings(lines, at(size), path);
    }
    if (!lines.length) throw new Error("svg.fit: the text is blank");
    var path = parentPath(parent);
    var base = without(unturned(attrs), ["font-size"]);
    var st = base.style;
    var decls = parseStyle(typeof st === "object" && st ? styleText(st) : String(st || "")).filter(function (d) {
      return d[0] !== "font-size" && d[0] !== "font";
    });
    function at(size) {
      var a = without(base, []);
      a.style = decls.concat([["font-size", size + "px"]]).map(function (d) {
        return d[0] + ":" + d[1];
      }).join(";");
      return a;
    }
    var big = sizesAt(100), small = sizesAt(50);
    var size = Infinity;
    for (var i = 0; i < lines.length; i++) {
      var per = (big[i].width - small[i].width) / 50;
      var rest = big[i].width - per * 100;
      if (per <= 0) continue;
      if (rest >= width) throw new Error("svg.fit: '" + (runs ? plain(lines[i]) : lines[i]) + "' is wider than " + width + " at any font size");
      size = Math.min(size, (width - rest) / per);
    }
    if (!isFinite(size)) throw new Error("svg.fit: nothing to measure (no visible glyphs)");
    // Hinting makes small sizes a little less than linear: check, then round down.
    var widest = Math.max.apply(null, sizesAt(size).map(function (b) {
      return b.width;
    }));
    if (widest > width) size *= width / widest;
    return Math.floor(size * 1000) / 1000;
  }
  function path(d, attrs, parent) {
    var a = { d: d };
    var ks = keys(attrs);
    for (var j = 0; j < ks.length; j++) a[ks[j]] = attrs[ks[j]];
    return el("path", a, parent);
  }

  // Another SVG as one group: a file, or the text of an SVG. The same command as inkscape.place.
  function place(source, opts) {
    var p = without(opts, []);
    if (/^[\s\ufeff]*</.test(source)) p.svg = String(source);
    else p.path = String(source);
    if (isElement(p.parent)) {
      if (!p.parent.getAttribute("id")) p.parent.setAttribute("id", uid(p.parent.localName || "parent"));
      p.parent = p.parent.getAttribute("id");
    } else if (typeof p.parent === "string") p.parent = p.parent.replace(/^#/, "");
    var r = INK.place(p);
    (r.warnings || []).forEach(warn);
    delete r.warnings;
    return r;
  }

  // ---- layers

  function layers() {
    var out = [];
    var gs = D().getElementsByTagName("g");
    for (var i = 0; i < gs.length; i++) if (gs[i].getAttribute("inkscape:groupmode") === "layer") out.push(gs[i]);
    return out;
  }
  function layer(label, opts) {
    var create = !opts || opts.create === undefined ? true : !!opts.create;
    var all = layers();
    for (var i = 0; i < all.length; i++) if (all[i].getAttribute("inkscape:label") === label) return all[i];
    if (!create) return null;
    return el("g", { "inkscape:groupmode": "layer", "inkscape:label": label, id: uid("layer") }, root());
  }

  // ---- measuring

  function bbox(target) {
    var e = resolve(target);
    if (!e.getAttribute("id")) e.setAttribute("id", uid(e.localName || e.tagName));
    var id = e.getAttribute("id");
    var r = INK.query({ ids: [id] });
    var items = (r && r.items) || [];
    for (var i = 0; i < items.length; i++) {
      if (items[i].id === id) return { x: items[i].x, y: items[i].y, width: items[i].width, height: items[i].height };
    }
    throw new Error("svg.bbox: '" + id + "' has no visual bounding box (not rendered?)");
  }
  function length(v) {
    var m = /^\s*([+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?)\s*([a-zA-Z%]*)\s*$/.exec(v || "");
    if (!m) return null;
    var f = UNIT_PX[m[2].toLowerCase()];
    return f === undefined ? null : { n: parseFloat(m[1]), px: parseFloat(m[1]) * f };
  }
  function size() {
    var r = root();
    var vb = (r.getAttribute("viewBox") || "").split(/[\s,]+/).filter(Boolean).map(Number);
    var hasVb = vb.length === 4 && vb.every(isFinite) && vb[2] > 0 && vb[3] > 0;
    var w = length(r.getAttribute("width"));
    var h = length(r.getAttribute("height"));
    if (hasVb) return { width: vb[2], height: vb[3], viewBox: vb };
    var width = w ? w.px : 100;
    var height = h ? h.px : 100;
    return { width: width, height: height, viewBox: [0, 0, width, height] };
  }

  function codesApi() { return Object.assign({ resolve: resolve, length: length, warn: warn, root: root() }, api); }
  var api = {
    byId: byId,
    $: function (css) {
      return D().querySelector(css);
    },
    $$: function (css) {
      return Array.prototype.slice.call(D().querySelectorAll(css));
    },
    el: el,
    text: text,
    runs: function (target) {
      var t = readText(resolve(target), "svg.runs");
      if (t.broken) t.no("Inkscape drops the line break in it, and browsers draw a space");
      return t.runs;
    },
    path: path,
    measure: measure,
    wrap: wrap,
    hyphenate: hyphenate,
    fit: fit,
    uid: uid,
    place: place,
    barcode: function (opts) { return natives.codes().barcode(codesApi(), opts); },
    qr: function (text, opts) { return natives.codes().qr(codesApi(), text, opts); },
    ticks: function (min, max, opts) { return natives.codes().ticks(min, max, opts); },
    slice: function (opts) { return natives.codes().slice(opts); },
    spread: function (labels, opts) { return natives.codes().spread(labels, opts); },
    layer: layer,
    layers: layers,
    style: style,
    bbox: bbox,
    size: size,
    toString: function () {
      return D().toString();
    },
  };
  Object.defineProperty(api, "root", { get: root, enumerable: true });
  return api;
} });
