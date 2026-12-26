"""gen_profile.py FOGRA39L_coated.icc: write src/profile_data.blood, the printer profile sumi has built in."""
import base64
import hashlib
import os
import sys
import zlib

SHA256 = "b35713ef7eff09349d4c3249e5f377736d06d8a2671c54712971a3546bf17c57"
data = open(sys.argv[1], "rb").read()
assert hashlib.sha256(data).hexdigest() == SHA256, "not the file named in THIRD-PARTY-NOTICES.md"
with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "src", "profile_data.blood"), "w") as f:
    f.write("namespace sumi\n\n// FOGRA39L_coated.icc by colord (CC0), zlib and base64, written by gen_profile.py; do not edit.\n")
    f.write(f'priv const FOGRA39_BYTES: u64 = {len(data)}\npriv const FOGRA39_ZLIB: str = "{base64.b64encode(zlib.compress(data, 9)).decode()}"\n')
