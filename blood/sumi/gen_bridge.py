# Writes src/bridge_data.blood from bridge/sumi_bridge: run from anywhere after editing the bridge.
import os
here = os.path.dirname(os.path.abspath(__file__))
names = ['__init__', 'server', 'rescue', 'util', 'ops_doc', 'ops_image', 'ops_layer', 'ops_text', 'ops_select', 'ops_path',
         'ops_draw', 'ops_filter', 'ops_color', 'ops_pixels', 'ops_pdb', 'ops_live', 'ops_movie', 'ops_psd', 'whole']
files = [f'sumi_bridge/{n}.py' for n in names]
have = sorted(f for f in os.listdir(os.path.join(here, 'bridge', 'sumi_bridge')) if f.endswith('.py'))
assert have == sorted(f[len('sumi_bridge/'):] for f in files), f'add new bridge files to names: {have}'
out = "namespace sumi\n\n/// The GIMP bridge files, written from bridge/ by gen_bridge.py.\n"
for i, f in enumerate(files):
    t = open(os.path.join(here, 'bridge', f)).read()
    assert '"####' not in t
    out += f'priv const BRIDGE_{i}: str = r####"{t}"####\n'
out += '\npub fn bridge_files() -> Vec<(str, str)> {\n    [\n'
out += ''.join(f'        ("{f}", BRIDGE_{i}),\n' for i, f in enumerate(files))
out += '    ]\n}\n'
open(os.path.join(here, 'src', 'bridge_data.blood'), 'w').write(out)
