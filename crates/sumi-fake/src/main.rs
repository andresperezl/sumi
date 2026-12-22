mod gimp;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio, exit};
use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [flag, secs] = args.as_slice()
        && flag == "--sleep"
    {
        sleep(secs.parse().unwrap());
    }
    let exe = std::env::current_exe().unwrap();
    let name = exe.file_stem().unwrap().to_string_lossy().into_owned();
    let dir = exe.parent().unwrap().to_path_buf();
    match name.strip_prefix("fake-").unwrap_or(&name) {
        "inkscape-normal" => inkscape(&args, false),
        "inkscape-exit" => inkscape(&args, true),
        "inkscape-silent" => {
            if !version_or_actions(&args) {
                sleep(600)
            }
        }
        // fc-match that outlasts any limit
        "fc-match" | "sumi-fc-match" => sleep(30),
        "says-hello" => say("hello\n"),
        "says-hello-9-9" => say("hello 9.9\n"),
        "says-potrace" => say("potrace 1.16. fake\n"),
        other if other.starts_with("gimp-") => gimp::run(&other["gimp-".len()..]),
        other => match other.strip_prefix("potrace-") {
            Some(mode) => potrace(mode, &args, &dir),
            None => {
                eprintln!("sumi-fake: no behaviour called {name:?}");
                exit(99);
            }
        },
    }
}

fn sleep(secs: u64) -> ! {
    std::thread::sleep(Duration::from_secs(secs));
    exit(0)
}

fn say(text: &str) {
    print!("{text}");
}

fn die() -> ! {
    sumi_core::sys::kill(std::process::id());
    exit(137)
}

fn me() -> PathBuf {
    std::env::current_exe().unwrap()
}

/// What `sleep N &` leaves behind: a process of the same group holding our output.
fn sleep_in_background(secs: u64) -> u32 {
    Command::new(me())
        .args(["--sleep", &secs.to_string()])
        .stdin(Stdio::null())
        .spawn()
        .unwrap()
        .id()
}

/// What a plain `sleep N` in a shell does: waits for a child.
fn sleep_in_child(secs: u64) {
    let _ = Command::new(me())
        .args(["--sleep", &secs.to_string()])
        .status();
}

fn drain_stdin() -> Vec<u8> {
    let mut all = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut all);
    all
}

fn version_or_actions(args: &[String]) -> bool {
    match args.first().map(String::as_str) {
        Some("--version") => println!("Inkscape 1.4.4 (fake)"),
        Some("--action-list") => {
            print!("select-by-id          :  Select by ID\nfile-open             :  Open file\n")
        }
        _ => return false,
    }
    true
}

fn inkscape(args: &[String], exits: bool) {
    if version_or_actions(args) {
        return;
    }
    if exits {
        exit(3);
    }
    let out = std::io::stdout();
    let mut out = out.lock();
    let _ = out.write_all(b"> ");
    let _ = out.flush();
    let mut stdin = std::io::stdin().lock();
    let mut line = Vec::new();
    loop {
        line.clear();
        let mut byte = [0u8];
        let complete = loop {
            match stdin.read(&mut byte) {
                Ok(1) if byte[0] == b'\n' => break true,
                Ok(1) => line.push(byte[0]),
                _ => break false,
            }
        };
        if !complete {
            return;
        }
        let _ = out.write_all(&line);
        let _ = out.write_all(b"\n");
        let _ = out.flush();
        let has = |w: &[u8]| line.windows(w.len()).any(|x| x == w);
        if has(b"hang") {
            sleep_in_child(600);
        } else if has(b"die") {
            die();
        } else if has(b"warn") {
            eprintln!("InkscapeApplication::parse_actions: could not find action for: warn");
        }
        let _ = out.write_all(b"> ");
        let _ = out.flush();
    }
}

fn append(path: &Path, text: &str) {
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    f.write_all(text.as_bytes()).unwrap();
}

fn answer(dir: &Path) {
    drain_stdin();
    let svg = std::fs::read(dir.join("answer.svg")).unwrap();
    let mut out = std::io::stdout();
    let _ = out.write_all(&svg);
    let _ = out.flush();
}

/// Answers `--version`, then (when asked to trace) notes in `log` that it ran and acts out `mode`.
fn potrace(mode: &str, args: &[String], dir: &Path) {
    if args.first().map(String::as_str) == Some("--version") {
        println!("potrace 1.16. fake");
        return;
    }
    append(&dir.join("log"), "ran\n");
    let note = |name: &str, text: String| std::fs::write(dir.join(name), text).unwrap();
    match mode {
        "refuse" => exit(3),
        "sleep" => sleep_in_child(300),
        "tree" => {
            note("pid", format!("{}\n", std::process::id()));
            note("child", format!("{}\n", sleep_in_background(300)));
            sleep_in_child(300);
        }
        "flood" => {
            note("pid", format!("{}\n", std::process::id()));
            let mut out = std::io::stdout();
            while out.write_all(b"<path d=\"M0 0z\"/>\n").is_ok() {}
        }
        "bad-bitmap" => {
            drain_stdin();
            eprintln!("potrace: bad bitmap");
            exit(1);
        }
        "killed" => die(),
        "once" => {
            let counter = dir.join("n");
            let n: u32 = std::fs::read_to_string(&counter)
                .ok()
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(0);
            note("n", format!("{}\n", n + 1));
            if n == 0 {
                answer(dir);
            } else {
                drain_stdin();
                exit(1);
            }
        }
        "record" => {
            note("argv", args.iter().map(|a| format!("{a}\n")).collect());
            note(
                "env",
                std::env::vars_os()
                    .map(|(k, v)| format!("{}={}\n", k.to_string_lossy(), v.to_string_lossy()))
                    .collect(),
            );
            note(
                "pwd",
                format!("{}\n", std::env::current_dir().unwrap().display()),
            );
            std::fs::write(dir.join("stdin"), drain_stdin()).unwrap();
            exit(9);
        }
        "answer" => answer(dir),
        "answer-leave-child" => {
            answer(dir);
            note("child", format!("{}\n", sleep_in_background(300)));
        }
        "answer-limits" => {
            note(
                "limits",
                std::fs::read_to_string("/proc/self/limits").unwrap_or_default(),
            );
            answer(dir);
        }
        other => {
            eprintln!("sumi-fake: no potrace behaviour called {other:?}");
            exit(99);
        }
    }
}
