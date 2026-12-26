# Third-party notices

sumi's own code is under its [LICENSE](LICENSE). The `sumi` binary also contains the software and data below, each
under its own licence. A release archive carries these notices and every licence text in `THIRD-PARTY-LICENSES`.

## Psychoscript (the script engine)

- Source: <https://github.com/anomalyco/psychoscript>, commit `02a954549d25e0fe9feaaa66fe1cdd1566300155`, kept in
  [`blood/vendor/psychoscript`](blood/vendor/psychoscript/VENDOR) with the patches in
  [`blood/patches/psychoscript`](blood/patches/psychoscript/README.md).
- Copyright (c) 2026 Anomaly. MIT License: [`blood/vendor/psychoscript/LICENSE`](blood/vendor/psychoscript/LICENSE).
- It carries no third-party code of its own; its Unicode case mapping comes from Blood's standard library (below).
- Its Unicode normalization tables, `blood/vendor/psychoscript/src/builtin/normalize_data.blood`, are sumi's addition
  (patch 0015): `blood/vendor/psychoscript/gen_normalize.py` generates them from the Unicode Character Database 16.0.0
  (`UnicodeData.txt`, `DerivedNormalizationProps.txt`), <https://www.unicode.org/Public/16.0.0/ucd/>, under the Unicode
  License V3, below.

## Blood's standard library and runtime

What sumi uses of them is compiled and linked into the binary.

- Source: <https://github.com/anomalyco/blood>, v0.0.22 (commit `0d07ddcf89721ce27cff19f8a346029fc0f28937`).
- Copyright (c) 2026 Anomaly. MIT License (the text is the same as Psychoscript's, above).
- Blood names works its standard library derives from in its
  [THIRD-PARTY-NOTICES.md](https://github.com/anomalyco/blood/blob/0d07ddcf89721ce27cff19f8a346029fc0f28937/THIRD-PARTY-NOTICES.md),
  where their licence texts are. Those in the parts sumi can link:
  - Unicode character data and property tables (`std/unicode.blood`): Unicode License V3, below.
  - Żmij, shortest round-trip number formatting (`std/text/f32.blood`, `std/text/f64.blood`): Copyright (c) 2025
    Victor Zverovich, MIT License, <https://github.com/vitaut/zmij>.
  - Dragonbox, the same files: Copyright 2020-2025 Junekey Jeon, Apache License 2.0 with LLVM Exceptions,
    <https://github.com/jk-jeon/dragonbox>.
  - Zstandard's optimal parser, re-implemented for DEFLATE (`std/compress/deflate/encode/`): Copyright (c) Meta
    Platforms, Inc. and affiliates, BSD License, <https://github.com/facebook/zstd>.
  - libdeflate's lazy match search (`std/compress/deflate/encode/mid.blood`): Copyright 2016 Eric Biggers, Copyright
    2024 Google LLC, MIT License, <https://github.com/ebiggers/libdeflate>.
  - FDLIBM coefficients and constants (`std/math/special.blood`, `std/math/exp.blood`), whose notice is:

    ```text
    Copyright (C) 1993 by Sun Microsystems, Inc. All rights reserved.

    Developed at SunPro, a Sun Microsystems, Inc. business.
    Permission to use, copy, modify, and distribute this software
    is freely granted, provided that this notice is preserved.
    ```

## Blood's packages

Fetched from the same Blood commit at sumi's build and pinned by content in [`blood/package.lock`](blood/package.lock);
each is Copyright (c) 2026 Anomaly, MIT License.

| Package | Folder at that commit | What it brings |
|---|---|---|
| `image` | `pkg/image` | image decoding and encoding; its VP8 loop filters, YUV-to-RGB coefficients and point upsampling follow image-rs 0.24.8 (Copyright (c) PistonDevelopers and image-rs contributors, MIT License or Apache License 2.0, <https://github.com/image-rs/image>) |
| `xml` | `pkg/xml` | the XML scanner and escaper |
| `color` | `pkg/color` | colour spaces and CSS colours |
| `svg` | `pkg/svg` | the SVG parser and renderer |
| `pdf` | `pkg/pdf` | the PDF parser |
| `jsonrpc` | `pkg/jsonrpc` | the JSON-RPC codec for MCP |
| `regex` | `pkg/regex` | the regular expressions of Psychoscript; carries Unicode data (Unicode License V3, below) |

`verify` (`pkg/verify`) is used only by tests and is not in the binary.

## Printer profile

`blood/sumi/src/profile_data.blood` holds `FOGRA39L_coated.icc`, made by colord from the FOGRA39L characterisation data
(<https://github.com/hughsie/colord>, `data/profiles/FOGRA39L_coated.iccprofile.xml`; the file as in CTAN's `colorprofiles`,
SHA-256 `b35713ef7eff09349d4c3249e5f377736d06d8a2671c54712971a3546bf17c57`). It is dedicated to the public domain under
CC0 1.0, <https://creativecommons.org/publicdomain/zero/1.0/>; the file says "This profile is free of known copyright
restrictions." `blood/sumi/gen_profile.py` writes it, unchanged but packed. A PDF exported for print carries it.

## Hyphenation patterns

`blood/svgdom/src/hyphen_data.blood` holds the patterns `svg.hyphenate` splits words by, from hyph-utf8
(<https://github.com/hyphenation/tex-hyphen>, commit `5684c0f5`, `hyph-utf8/tex/generic/hyph-utf8/patterns/tex/`).
`blood/svgdom/gen_hyphens.py` writes it: the patterns and listed exceptions of these files, sorted and packed.
Danish, Italian and Polish are used under the MIT licence their files offer.

| Language | File | Copyright | Licence | SHA-256 |
|---|---|---|---|---|
| Danish | `hyph-da.tex` | Copyright (C) 1994 Frank Jensen | MIT | `23e0a50f0c20d632be06f973e700323463961eac737bb14f6c3787675a4f5575` |
| German | `hyph-de-1996.tex` | Copyright (c) 2013-2024 Stephan Hennig, Werner Lemberg, Günter Milde, Sander van Geloven, Georg Pfeiffer, Gisbert W. Selke, Tobias Wendorf, Keno Wehr | MIT | `374ad1ce3263f8a2791ec070ef9b516c532dae64456f3fb656e617e8ae53a9d3` |
| British English | `hyph-en-gb.tex` | Copyright (C) 1992, 1996, 2005, 2016 Dominik Wujastyk, Graham Toal | MIT | `e95bb4ab350f620c41c231c4785d7bdb4f91949d3e631b30e08b3ead3c340a52` |
| American English | `hyph-en-us.tex` | Copyright (C) 1990, 2004, 2005 Gerard D.C. Kuiken | its own, below | `f4ffcd96c5cbc886bdad23f95dcae8edc3cd3620eae62f7946eceda97c4e68f8` |
| Spanish | `hyph-es.tex` | Copyright (C) 1993, 1997 Javier Bezos, 2001-2019 Javier Bezos, CervanTeX | MIT | `6a2e5f39a991a23d1cd8a23dbd0f6fe96a9f07561a6695f4f3320f47030e236c` |
| French | `hyph-fr.tex` | Copyright (C) 1994-2002 Daniel Flipo, Bernard Gaulle, 2016 Arthur Reutenauer | MIT | `526cad6fe8f52fcd3caa3fcaf667cb1740cfc14bca198680e00dc343a84594de` |
| Italian | `hyph-it.tex` | Copyright (C) 2008-2011 Claudio Beccari | MIT | `6ce56ed6ed2ca7c0688838e366e6595e0429f984f4fc6e96ec045cebb1e76a47` |
| Dutch | `hyph-nl.tex` | Copyright (C) 1996 Piet Tutelaers | MIT | `d21499bfbee53e4d50e867ef92a41fd28b65725d7c91c980e4f8f02889bf6b2a` |
| Polish | `hyph-pl.tex` | Copyright (C) 1987-1995 Hanna Kołodziejska, Bogusław Jackowski, Marek Ryćko | MIT | `83ddbbd21bc06a44bc4f4a4c49c38782e809cff5f026b764c044daa29e818843` |
| Portuguese | `hyph-pt.tex` | Copyright (C) 1987, 1994, 1996, 2015 Pedro J. de Rezende, 1996, 2015 J. Joao Dias Almeida, 2024 Leonardo Araujo and Aline Benevides | BSD, 3 clauses | `c110a39e501db372d1d755e1c64464321a2efa7d8e9617f66001000389b941f2` |

American English:

```text
Copying and distribution of this file, with or without modification,
are permitted in any medium without royalty provided the copyright
notice and this notice are preserved.
```

MIT:

```text
Permission is hereby granted, free of charge, to any person
obtaining a copy of this software and associated documentation
files (the "Software"), to deal in the Software without
restriction, including without limitation the rights to use,
copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the
Software is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice shall be
included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES
OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT
HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR
OTHER DEALINGS IN THE SOFTWARE.
```

Portuguese:

```text
Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:
* Redistributions of source code must retain the above copyright
  notice, this list of conditions and the following disclaimer.
* Redistributions in binary form must reproduce the above copyright
  notice, this list of conditions and the following disclaimer in the
  documentation and/or other materials provided with the
  distribution.
* Neither the name of the University of Campinas, of the University
  of Minho nor the names of its contributors may be used to endorse
  or promote products derived from this software without specific
  prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL PEDRO J. DE
REZENDE OR J.JOAO DIAS ALMEIDA BE LIABLE FOR ANY DIRECT, INDIRECT,
INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING,
BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS
OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED
AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT
LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY
WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
POSSIBILITY OF SUCH DAMAGE.
```

## Unicode line-breaking data

`blood/svgdom/src/lb_data.blood`, the tables sumi breaks lines by (UAX #14), is generated by
`blood/svgdom/gen_linebreak.py` from the Unicode Character Database 18.0.0 (`LineBreak.txt`, `EastAsianWidth.txt`,
`emoji-data.txt`, `DerivedGeneralCategory.txt`), <https://www.unicode.org/Public/18.0.0/ucd/>. The test fixture
`blood/svgdom/tests/linebreak.txt` is generated from `LineBreakTest.txt` of the same version; it is not in the binary.
Both are under the Unicode License V3:

```text
UNICODE LICENSE V3

COPYRIGHT AND PERMISSION NOTICE

Copyright © 1991-2026 Unicode, Inc.

NOTICE TO USER: Carefully read the following legal agreement. BY
DOWNLOADING, INSTALLING, COPYING OR OTHERWISE USING DATA FILES, AND/OR
SOFTWARE, YOU UNEQUIVOCALLY ACCEPT, AND AGREE TO BE BOUND BY, ALL OF THE
TERMS AND CONDITIONS OF THIS AGREEMENT. IF YOU DO NOT AGREE, DO NOT
DOWNLOAD, INSTALL, COPY, DISTRIBUTE OR USE THE DATA FILES OR SOFTWARE.

Permission is hereby granted, free of charge, to any person obtaining a
copy of data files and any associated documentation (the "Data Files") or
software and any associated documentation (the "Software") to deal in the
Data Files or Software without restriction, including without limitation
the rights to use, copy, modify, merge, publish, distribute, and/or sell
copies of the Data Files or Software, and to permit persons to whom the
Data Files or Software are furnished to do so, provided that either (a)
this copyright and permission notice appear with all copies of the Data
Files or Software, or (b) this copyright and permission notice appear in
associated Documentation.

THE DATA FILES AND SOFTWARE ARE PROVIDED "AS IS", WITHOUT WARRANTY OF ANY
KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT OF
THIRD PARTY RIGHTS.

IN NO EVENT SHALL THE COPYRIGHT HOLDER OR HOLDERS INCLUDED IN THIS NOTICE
BE LIABLE FOR ANY CLAIM, OR ANY SPECIAL INDIRECT OR CONSEQUENTIAL DAMAGES,
OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS,
WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION,
ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THE DATA
FILES OR SOFTWARE.

Except as contained in this notice, the name of a copyright holder shall
not be used in advertising or otherwise to promote the sale, use or other
dealings in these Data Files or Software without prior written
authorization of the copyright holder.
```
