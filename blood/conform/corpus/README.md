# The conform corpus

Each `*.json` file is a list of cases, run in file order and, within a file, in list order. A case runs its `setup`
steps and then `cmd` with `params` (or the command line `argv`) in the named `session`; cases that share a session share
its daemon. `name` names the case's records in `../baseline/` (0.4.1's answers) and `../expected/` (0.5.0's, where it
differs). `from` says where the case comes from or what it is for; a `crates/…/*.rs:name` there is a test or a source
file of sumi 0.4.1, which exist at the `v0.4.1` tag.
