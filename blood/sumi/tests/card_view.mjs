// The card's script against a pretended host, a stub page and a clock the test moves.
import { readFileSync } from "node:fs";
import vm from "node:vm";

const html = readFileSync(new URL("../texts/card.html", import.meta.url), "utf8");
const script = html.slice(html.indexOf("<script>") + 8, html.lastIndexOf("</script>"));

function page() {
  let now = 1e12, timers = [], nextTimer = 1, listeners = {};
  const sent = [];
  const els = {};
  const el = () => ({
    textContent: "", hidden: false, onclick: null, children: [], scrollLeft: 0, scrollWidth: 0, className: "",
    style: { setProperty() {} }, classList: { toggle() {} },
    append(...c) { this.children.push(...c); }, replaceChildren(...c) { this.children = c; },
    removeAttribute(k) { delete this[k]; }, getBoundingClientRect: () => ({ height: 100 }),
  });
  class FakeDate extends Date { static now() { return now; } }
  const ctx = {
    Date: FakeDate, Map, Promise, Error, JSON, Math,
    setTimeout: (fn, ms) => { const id = nextTimer++; timers.push({ id, at: now + ms, fn }); return id; },
    clearTimeout: (id) => { timers = timers.filter((t) => t.id !== id); },
    ResizeObserver: class { observe() {} },
    document: {
      hidden: false,
      body: el(),
      documentElement: { scrollWidth: 0, style: { setProperty() {} } },
      getElementById: (id) => (els[id] ??= el()),
      createElement: () => el(),
      addEventListener: (k, f) => { listeners[k] = f; },
    },
    window: {
      parent: { postMessage: (m) => sent.push(m) },
      addEventListener: (k, f) => { listeners[k] = f; },
    },
  };
  vm.runInNewContext(script, ctx);
  const settle = () => new Promise((r) => setImmediate(r));
  return {
    els, sent,
    async tick(ms) {
      const end = now + ms;
      for (;;) {
        timers.sort((a, b) => a.at - b.at);
        const t = timers[0];
        if (!t || t.at > end) break;
        timers.shift(); now = t.at; t.fn(); await settle();
      }
      now = end; await settle();
    },
    async host(m) { listeners.message({ data: { jsonrpc: "2.0", ...m } }); await settle(); },
    calls: () => sent.filter((m) => m.method === "tools/call"),
    settle,
  };
}

// A session of three changes, each with a picture.
const changes = [1, 2, 3].map((seq) => ({ seq, kind: "round", round: seq, picture: true }));
let ending = { state: "running", recoverable: false };
function answer(args) {
  const picture = args.frame ?? (args.shown === 3 ? null : 3);
  const s = { session: "s", ...ending, document: "d.svg", seq: 3, more: false, superseded: false, picture,
    changes: args.after != null ? changes.filter((c) => c.seq > args.after) : changes };
  const content = [{ type: "text", text: "s" }];
  if (picture != null) content.push({ type: "image", mimeType: "image/png", data: "p" + picture });
  return { content, structuredContent: s };
}

async function opened() {
  const p = page();
  await p.host({ id: p.sent[0].id, result: { hostContext: { availableDisplayModes: ["inline"] } } });
  await p.host({ method: "ui/notifications/tool-result", params: { _meta: { "io.github.andresperezl.sumi/card": { session: "s", card: 1 } } } });
  const first = p.calls().at(-1);
  await p.host({ id: first.id, result: answer(first.params.arguments) });
  return p;
}
const reply = (p, m) => p.host({ id: m.id, result: answer(m.params.arguments) });
const cell = (p, seq) => p.els.strip.children.find((c) => c.title.startsWith("change " + seq + " "));

const tests = {
  async "a click on the strip while a poll is out is not lost"() {
    const p = await opened();
    await p.tick(2000);
    const poll = p.calls().at(-1);
    if (poll.params.arguments.frame != null) throw new Error("expected a poll");
    cell(p, 1).onclick();
    await reply(p, poll);
    const step = p.calls().at(-1);
    if (step.params.arguments.frame !== 1) throw new Error("the click was dropped: " + JSON.stringify(step.params.arguments));
    await reply(p, step);
    if (!p.els.round.textContent.startsWith("change 1") || p.els.live.hidden) throw new Error("not stepped back: " + p.els.round.textContent);
  },
  async "Live pressed while a step is out goes on polling"() {
    const p = await opened();
    cell(p, 2).onclick();
    await p.settle();
    const step = p.calls().at(-1);
    p.els.live.onclick();
    await reply(p, step);
    const before = p.calls().indexOf(step) + 1;
    await p.tick(2500);
    const after = p.calls().slice(before);
    if (!after.some((m) => m.params.arguments.frame == null)) throw new Error("no poll after Live");
    await reply(p, after.at(-1));
    if (!p.els.live.hidden || !p.els.round.textContent.startsWith("change 3")) throw new Error("not live: " + p.els.round.textContent);
  },
  async "a closed session stops the polls unless it can resume"() {
    for (const recoverable of [false, true]) {
      const p = await opened();
      ending = { state: "closed", recoverable };
      try {
        await p.tick(2000);
        await reply(p, p.calls().at(-1));
        const out = p.calls().length;
        await p.tick(12000);
        if ((p.calls().length > out) !== recoverable) throw new Error("recoverable " + recoverable + ": polls after closed: " + (p.calls().length - out));
      } finally { ending = { state: "running", recoverable: false }; }
    }
  },
  async "never two calls out at once"() {
    const p = await opened();
    await p.tick(2000);
    cell(p, 1).onclick(); cell(p, 2).onclick();
    await p.settle();
    const out = p.calls().length;
    await p.tick(5000);
    if (p.calls().length !== out) throw new Error("a second call went out before the first was answered");
  },
};

let failed = 0;
for (const [name, t] of Object.entries(tests)) {
  try { await t(); console.log("ok   " + name); }
  catch (e) { failed++; console.log("FAIL " + name + ": " + e.message); }
}
process.exit(failed ? 1 : 0);
