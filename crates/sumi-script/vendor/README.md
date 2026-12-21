# Vendored linkedom

`linkedom.bundle.js` is linkedom 0.18.15 (ISC, LICENSE.linkedom) with the packages it depends on
(LICENSE.bundled) bundled for QuickJS:

```sh
npm i linkedom@0.18.15
bun build entry.js --target=browser --format=iife --minify --outfile=out.js
(echo 'globalThis.Intl={NumberFormat:function(l,o){return{format:(n)=>String(+n.toFixed((o&&o.maximumFractionDigits)||6))}}};'; cat out.js) > linkedom.bundle.js
```

The one-line `Intl` shim exists because QuickJS has no `Intl` and linkedom's CSS code creates an
`Intl.NumberFormat` at load time. After evaluation the bundle defines `globalThis.__dom =
{DOMParser}`; the engine deletes `Intl` and `__dom` from the global object after taking what it
needs. Spike: parse+serialize of all 23 `/usr/share/inkscape/examples/*.svg` renders
pixel-identically in Inkscape 1.4.4.
