# Reference answers for the rooting cases

One record per case of `blood/conform/corpus/54-script-rooting.json`: the case's form run in Node v26.15.0
(`node --version`), with `TZ=UTC`, through the same result encoder, in the shape `conform record` writes. Node is the
reference for the standard's built-ins and for `Buffer` and `URL`. CI compares sumi's record of that file with these
(`scripts/conform-pair.sh`); where sumi is known to answer otherwise, `../expected/` holds sumi's answer and why.

`scripts/gen-rooting-corpus.py --reference` rewrites them (needs `node`). An entry of `../entries.json` with
`reference_from` keeps its record here, and its `reference_note` says why: sumi's own API, which Node does not have,
takes sumi 0.4.1's answer, and the two cases where Node's answer is not the standard's hold the standard's.
