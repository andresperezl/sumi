use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn sumi_bin() -> PathBuf {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let bin = root.join(format!("target/debug/sumi{}", std::env::consts::EXE_SUFFIX));
    if !bin.exists() {
        let ok = Command::new("cargo")
            .args(["build", "-p", "sumi-cli"])
            .current_dir(&root)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        assert!(ok, "cargo build -p sumi-cli failed");
    }
    bin
}

#[test]
fn stdio_roundtrip_and_eof() {
    let rt = tempfile::tempdir().unwrap();
    let mut child = Command::new(sumi_bin())
        .args(["mcp", "--runtime-dir"])
        .arg(rt.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut send = |v: Value| -> Value {
        writeln!(stdin, "{v}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };
    let r = send(
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
    );
    assert_eq!(r["result"]["serverInfo"]["name"], "sumi");
    let r = send(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}));
    assert!(r["result"]["tools"].as_array().unwrap().len() > 5);
    let r = send(
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"session_list","arguments":{}}}),
    );
    assert!(
        r["result"]["structuredContent"]["sessions"].is_array(),
        "{r}"
    );
    drop(stdin);
    let status = child.wait().unwrap();
    assert!(status.success(), "{status:?}");
}

#[test]
fn stdio_malformed_json() {
    let rt = tempfile::tempdir().unwrap();
    let mut child = Command::new(sumi_bin())
        .args(["mcp", "--runtime-dir"])
        .arg(rt.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    writeln!(stdin, "{{not json").unwrap();
    stdin.flush().unwrap();
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    let r: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(r["error"]["code"], -32700);
    // Bytes that are not UTF-8 are one more bad line, not the end of the server.
    for (sent, code) in [
        (&b"\x00\xff\xfe\n"[..], json!(-32700)),
        (
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n",
            Value::Null,
        ),
    ] {
        stdin.write_all(sent).unwrap();
        line.clear();
        out.read_line(&mut line).unwrap();
        let r: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(r["error"]["code"], code);
    }
    drop(stdin);
    assert!(child.wait().unwrap().success());
}
