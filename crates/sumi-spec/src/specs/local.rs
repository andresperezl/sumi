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
