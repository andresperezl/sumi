#!/usr/bin/env python3
"""What every script and test that starts GIMP, Inkscape or potrace checks first: the directories those
programs write to (preferences, recent files, caches) must not be the real home's. The same rule, in Rust,
is `sumi_core::testing::require_private_home`.

As a program: exits 1 with the reason when the environment is not private. As a module: `require_private_home()`.
"""
import os
import sys

VARS = ("XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME")


def _refusal(var, why):
    return (f"{var} {why}. A test that starts GIMP, Inkscape or potrace must not write into your home: run it "
            "through cargo (`.cargo/config.toml` sets these), or set XDG_CONFIG_HOME, XDG_DATA_HOME, "
            "XDG_CACHE_HOME and XDG_STATE_HOME to directories under target/test-home.")


def check(env=None):
    """None when the environment is private, else the reason it is not."""
    env = os.environ if env is None else env
    home = env.get("HOME") or env.get("USERPROFILE")
    roots = []
    if home:
        roots += [os.path.join(home, d) for d in (".config", ".local", ".cache")]
        if sys.platform == "darwin":
            roots.append(os.path.join(home, "Library"))
    if sys.platform == "win32":
        roots += [env[v] for v in ("APPDATA", "LOCALAPPDATA") if env.get(v)]
    roots = [os.path.normcase(os.path.realpath(r)) for r in roots]
    for var in VARS:
        value = env.get(var)
        if not value:
            return _refusal(var, "is not set, so the programs would use their default under the real home")
        try:
            os.makedirs(value, exist_ok=True)
        except OSError as e:
            return _refusal(var, f"({value}) cannot be used: {e}")
        real = os.path.normcase(os.path.realpath(value))
        for root in roots:
            if real == root or real.startswith(root + os.sep):
                return _refusal(var, f"resolves to {real}, inside {root}")
    return None


def require_private_home(env=None):
    why = check(env)
    if why:
        raise SystemExit(why)


if __name__ == "__main__":
    require_private_home()
