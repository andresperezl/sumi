# The conform corpus

Each `*.json` file is a list of cases, run in file order and, within a file, in list order. A case runs its `setup`
steps and then `cmd` with `params` (or the command line `argv`) in the named `session`; cases that share a session share
its daemon. `name` names the case's record file, and its chosen 0.5.0 answer in `../expected/` where it differs.
`from` says where the case comes from or what it is for; a `crates/…/*.rs:name` there is a test or a source file of
sumi 0.4.1, which exist at the `v0.4.1` tag.

The corpus is recorded with sumi 0.4.1 and with the new build on the same machine, so both answer with its GIMP,
Inkscape and fonts, and the two records are compared with `../ignore/` and `../expected/`. No record is committed: one
holds only on the machine that made it. `scripts/conform-pair.sh SUMI CONFORM` does it all, as CI does: it downloads
0.4.1's Linux release, checks it against the pinned sum, records both and compares.
The corpus expects the fonts CI installs (`FONTS` in `.github/workflows/ci.yml`: DejaVu, Liberation, Noto, Noto Emoji
and WenQuanYi Zen Hei); without fonts for Thai, Khmer and Myanmar, conform-pair says which three cases will differ.
