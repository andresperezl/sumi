# Lines: a path shape (`.result.out.elapsed_ms`, indices as `[]`), or `FILE.json:SHAPE` for one recorded case.
# A shape listed here is ignored when two records are compared; only fields that change from one run to the next
# (times, pids, memory and disk figures) go here.
# `~ SHAPE` (or `~ FILE.json:SHAPE`): the value depends on the machine or slot; only its kind (null, bool, number, string, list, object) is compared.
#
# Chosen differences of 0.5.0 from 0.4.1. Each is an entry in a DIFFERENCES.md (what changed, why, what an agent
# writes now) plus one of:
# - a directive here, for a rule-shaped difference, under a comment naming its DIFFERENCES.md section:
#   `@ numbers TOL`: two numbers agree when equal to TOL relative (`16.0` and `16`);
#   `@ script-error-exit N`: a SCRIPT_ERROR with a cause may exit N where 0.4.1 exited with the cause's status.
# - an expected record, where content changed: `expected/CASE.json`, an object of exact paths as compare prints them
#   (`.result.out[1].result.structuredContent.document`) to 0.5.0's values, and `#why` naming the DIFFERENCES.md
#   section. compare reads it from `expected/` beside the first record's directory (`A_DIR/../expected`;
#   scripts/conform-pair.sh links it there) and puts those values into 0.4.1's record, so the field is still
#   compared and a regression in it is caught. A path 0.4.1's record does not have is reported as a difference;
#   `+PATH` adds a member it lacks.
#   Pin only what 0.5.0 changed on purpose, never what depends on the machine (fonts, byte counts, host versions).
# Whole-field ignores are never used for a chosen difference.
