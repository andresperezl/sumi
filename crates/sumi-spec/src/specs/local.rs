//! Commands answered by the CLI or MCP process itself, without a session daemon.

use crate::schema::b::*;
use crate::schema::*;
use serde_json::json;

fn local(
    name: &'static str,
    summary: &'static str,
    description: &'static str,
    params: serde_json::Value,
    result: serde_json::Value,
) -> CommandSpec {
    CommandSpec {
        script: ScriptAccess::Refused,
        ..spec(
            name,
            Scope::Local,
            "help",
            summary,
            description,
            params,
            result,
        )
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        local(
            "guide",
            "Print the reference guide, or one topic",
            "Topics are the guide's ## headings.",
            obj(
                vec![("topic", str("Heading text, case-insensitive prefix"))],
                &[],
            ),
            out(vec![("text", str(""))]),
        ),
        local(
            "describe",
            "Show one command's parameters (full: schemas and examples)",
            "",
            obj(
                vec![
                    ("command", str("Command name, e.g. gimp.layer.new")),
                    (
                        "full",
                        def(
                            boolean("Return the JSON schemas and examples too"),
                            json!(false),
                        ),
                    ),
                ],
                &["command"],
            ),
            out(vec![
                ("text", str("")),
                ("spec", object("Present with full:true")),
            ]),
        ),
        local(
            "search",
            "Find commands by words",
            "",
            obj(
                vec![(
                    "query",
                    str("Words to find in command names and descriptions"),
                )],
                &["query"],
            ),
            out(vec![(
                "commands",
                arr(object("{name, summary, scope}"), ""),
            )]),
        ),
        CommandSpec {
            mcp_tool: true,
            ..local(
                "session.list",
                "List sessions in this runtime root; closed ones are only counted (hidden) unless all:true",
                "Reads manifests and probes sockets; never starts a daemon. Closed sessions (stopped with nothing to resume) are hidden unless all:true; a stopped session with recoverable:true wakes with its document on its next command.",
                obj(
                    vec![(
                        "all",
                        def(boolean("Also list closed sessions"), json!(false)),
                    )],
                    &[],
                ),
                out(vec![
                    (
                        "sessions",
                        arr(
                            object(
                                "{name, state: running|parked|stopped, document (false: none is open, e.g. after a failed session.open), backend, doc_path, dirty, pid, recoverable}",
                            ),
                            "",
                        ),
                    ),
                    (
                        "hidden",
                        int(
                            "Closed sessions (nothing left to resume) not listed; all:true lists them",
                        ),
                    ),
                ]),
            )
        },
        local(
            "session.stop_all",
            "Close every running session in this runtime root",
            "Unsaved changes are lost. Parked sessions are not touched: they run nothing and keep their document until session.close.",
            empty(),
            out(vec![("stopped", arr(str(""), ""))]),
        ),
        CommandSpec {
            examples: vec![ex(
                json!({"limit": 10}),
                "The last ten changes, each with its picture if it has one",
            )],
            ..local(
                "session.history",
                "What happened to a session's document so far, with small pictures",
                "Reads from disk, so it also works for a parked or closed session and never starts or wakes one. Returns the newest `limit` changes between `after` and `before`, oldest first; `more` says that older ones were left out. A picture is a PNG of the whole canvas, at most 1024 px, and is there for states somebody watched or the agent previewed. Histories go 30 days after the session's last use.",
                obj(
                    vec![
                        (
                            "limit",
                            range(
                                def(int("How many changes at most"), json!(50)),
                                1.0,
                                10000.0,
                            ),
                        ),
                        ("before", int("Only changes with a smaller seq")),
                        ("after", int("Only changes with a larger seq")),
                    ],
                    &[],
                ),
                out(vec![
                    ("seq", int("The latest change")),
                    (
                        "changes",
                        arr(
                            object(
                                "{seq, doc, kind: new|open|round|undo|restore|recovered, round, cmd, client, origin, at_ms, width, height, same_as (the earlier seq whose state is back), lost_rounds, frame: {path, width, height} or null}",
                            ),
                            "",
                        ),
                    ),
                    ("more", boolean("Older ones were left out")),
                ]),
            )
        },
        local(
            "session.watch",
            "Follow one session, or --all, from outside: a JSON line per change and picture (CLI only)",
            "Runs until stopped. It never starts, wakes, changes or keeps alive a session, stays through parking and restarts, and with --all finds sessions that start later. Lines: session (state running|parked|closed|died|unsupported), change, frame (path of a PNG, at most 1024 px), error, and alive after 15 s without another. What was there before it started is for session.history to tell. While somebody watches, sumi draws a picture whenever the session has been quiet for a moment. docs/watch.md is the full contract.",
            obj(
                vec![(
                    "all",
                    def(
                        boolean("Every session in this runtime root, instead of --session"),
                        json!(false),
                    ),
                )],
                &[],
            ),
            out(vec![
                ("watch", int("Version of the line format: 1")),
                ("session", str("")),
                ("type", str("session, change, frame, error or alive")),
            ]),
        ),
        local(
            "doctor",
            "Check GIMP, Inkscape and the runtime directory",
            "",
            empty(),
            out(vec![
                ("ok", boolean("")),
                ("checks", arr(object("{name, ok, detail}"), "")),
            ]),
        ),
    ]
}
