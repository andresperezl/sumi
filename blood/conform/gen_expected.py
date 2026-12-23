# gen_expected.py CMP RECORD_DIR EXPECTED_DIR: an expected record for each listed difference, from the 0.5.0 recording.
import json, os, re, sys
cmp_file, rec, out = sys.argv[1:4]
WHY = [
    (r'serverInfo\.version$', 'DIFFERENCES.md "Version": the Blood build is sumi 0.5.0'),
    (r'^texts__help\.json$', 'DIFFERENCES.md "Version": the Blood build is sumi 0.5.0'),
    (r'structuredContent\.document$', 'DIFFERENCES.md "The card names an unsaved document"'),
    (r'content\[\d+\]\.text$', 'DIFFERENCES.md "Numbers": the text block repeats structuredContent as one JSON string'),
    (r'^texts__', 'DIFFERENCES.md "Exit status of a failed script" and "Texts describe this build": the guide and errors text'),
]
def value_at(v, path):
    for key, idx in re.findall(r'\.([^.\[]+)|\[(\d+)\]', path):
        v = v[key] if key else v[int(idx)]
    return v
cur, got = None, {}
for line in open(cmp_file):
    if 'missing in B' in line or 'cases differ' in line: continue
    if not line.startswith('  '): cur = line.strip(); continue
    m = re.match(r'\s+\S+\s+\((\S+)\)', line)
    got.setdefault(cur, []).append(m.group(1))
os.makedirs(out, exist_ok=True)
for case, paths in sorted(got.items()):
    rec_v = json.load(open(os.path.join(rec, case)))
    e = {}
    for p in paths:
        why = next(w for r, w in WHY if re.search(r, p) or re.search(r, case))
        if why not in e.get('#why', ''):
            e['#why'] = (e['#why'] + '; ' + why) if '#why' in e else why
        e[p] = value_at(rec_v, p)
    json.dump(e, open(os.path.join(out, case), 'w'), ensure_ascii=False, indent=1)
    print(case, len(paths), e['#why'])
