let svg = globalThis.svg;
let doc = globalThis.doc;
Object.defineProperty(globalThis, '__bindDoc', { enumerable: false, value: (d) => { doc = d; } });
