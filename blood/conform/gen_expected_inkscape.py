# gen_expected_inkscape.py CMP BASELINE_DIR RECORD_DIR EXPECTED_DIR: expected records for the listed differences of the Inkscape
# corpora (14-script-host's Inkscape examples, 20-dom, 22-inkscape-commands), from the 0.5.0 recording. Cases not matched here stay differences.
import json, os, re, sys
cmp_file, base, rec, out = sys.argv[1:5]
SV = 'blood/svgdom/DIFFERENCES.md'
ENGINE = 'blood/sumi/DIFFERENCES.md "Engine messages and stacks"'
# (case pattern, path pattern, why); the first match wins.
WHY = [
    (r'', r'\.build$', 'blood/sumi/DIFFERENCES.md "Version": the Blood build is sumi 0.5.0'),
    (r'^dom__core__(6|7)\.json$', r'\.error\.message$|\.stderr$', SV + ': "A command that replaces the document while `doc` has edits not yet written stops the run with …"'),
    (r'^dom__core__6\.json$', r'\.details\.line$', ENGINE + ': details.line is given in more cases'),
    (r'^dom__core__13\.json$', r'', ENGINE + ': TextDecoder words its refusal itself'),
    (r'^dom__edits_after_a_write_command_are_flushed_at_the_end__1\.json$', r'', ENGINE),
    (r'^dom__core__24\.json$', r'', SV + ': "`documentElement.namespaceURI` is the SVG namespace …"'),
    (r'^dom__(core__8|write_command_flushes_before_and_rebinds_after__[23])\.json$', r'\.same$|result\[0\]$', SV + ': "`doc` is one object for the whole run …"'),
    (r'^dom__linebreak__', r'', SV + ': "`svg.wrap` and `svg.text` with `width` break lines by Unicode\'s line-breaking rules …"'),
    (r'^dom__svg-helpers__6\.json$', r'', SV + ' "Edits that leave unreadable XML"'),
    (r'^script__host__inkscape_examples_', r'', SV + ': "A `<!DOCTYPE …>`, with the line break before it, and processing instructions … are kept as written"'),
    (r'^inkscape-cmd__render\.preview__reference\.json$', r'', 'blood/sumi/DIFFERENCES.md "image.compare resizes b with Blood\'s bilinear filter"'),
]
def value_at(v, path):
    for key, idx in re.findall(r'\.([^.\[]+)|\[(\d+)\]', path):
        v = v[key] if key else v[int(idx)]
    return v
def present(v, b, path):
    """`path`, or its nearest parent both records have (a field only one of them has is replaced with its parent)."""
    while True:
        try:
            value_at(v, path); value_at(b, path); return path
        except (KeyError, IndexError, TypeError):
            path = re.sub(r'(\.[^.\[]+|\[\d+\])$', '', path)
cur, got = None, {}
for line in open(cmp_file):
    if 'cases differ' in line: continue
    if not line.startswith('  '): cur = line.strip(); continue
    m = re.match(r'\s+\S+\s+\((\S+)\)', line)
    got.setdefault(cur, []).append(m.group(1))
os.makedirs(out, exist_ok=True)
left = []
for case, paths in sorted(got.items()):
    rec_v = json.load(open(os.path.join(rec, case)))
    base_v = json.load(open(os.path.join(base, case)))
    e, open_paths = {}, []
    for p in paths:
        why = next((w for c, r, w in WHY if re.search(c, case) and re.search(r, p)), None)
        if why is None: open_paths.append(p); continue
        if why not in e.get('#why', ''):
            e['#why'] = (e['#why'] + '; ' + why) if '#why' in e else why
        q = present(rec_v, base_v, p)
        e[q] = value_at(rec_v, q)
    if open_paths: left.append((case, open_paths)); continue
    for k in [k for k in e if not k.startswith('#')]:
        if any(o != k and not o.startswith('#') and (k.startswith(o + '.') or k.startswith(o + '[')) for o in e): del e[k]
    json.dump(e, open(os.path.join(out, case), 'w'), ensure_ascii=False, indent=1)
    print('expected', case, len(paths))
for case, ps in left: print('left', case, ps[:3])
