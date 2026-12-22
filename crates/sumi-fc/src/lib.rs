//! `sumi-fc-list` and `sumi-fc-match`, standing in for `fc-list` and `fc-match` as far as sumi uses them, for systems where fontconfig's tools are not
//! installed but Inkscape ships its library (Windows). Asking Inkscape's own copy means the answers
//! are the ones Inkscape draws with. Each call is a short-lived process: nothing is loaded into sumi.
//!
//! They are named apart so that sumi's folder on the PATH never shadows a real fontconfig.
//!
//! The command lines are those of the real tools: `fc-list [--format F]` and
//! `fc-match [--format F] [-s] [--] PATTERN`.

#[cfg(windows)]
mod windows;

/// What a command line asked for.
#[derive(Debug, PartialEq)]
pub struct Args {
    pub format: String,
    pub sorted: bool,
    pub pattern: Option<String>,
}

/// The formats of the tools when none is given.
pub fn parse(args: impl IntoIterator<Item = String>, default_format: &str) -> Result<Args, String> {
    let mut out = Args {
        format: default_format.to_string(),
        sorted: false,
        pattern: None,
    };
    let mut args = args.into_iter();
    let mut rest_is_pattern = false;
    while let Some(a) = args.next() {
        if rest_is_pattern {
            out.pattern = Some(a);
        } else if a == "--" {
            rest_is_pattern = true;
        } else if a == "--format" || a == "-f" {
            out.format = args.next().ok_or("--format needs a value")?;
        } else if let Some(f) = a.strip_prefix("--format=") {
            out.format = f.to_string();
        } else if a == "-s" || a == "--sort" {
            out.sorted = true;
        } else if a.starts_with('-') && a.len() > 1 {
            return Err(format!("unknown option {a}"));
        } else {
            out.pattern = Some(a);
        }
    }
    Ok(out)
}

/// `fc-list`: one formatted line per face.
pub fn list(args: impl IntoIterator<Item = String>) -> Result<String, String> {
    let a = parse(args, "%{=fclist}\n")?;
    #[cfg(windows)]
    return windows::list(&a);
    #[cfg(not(windows))]
    Err(unsupported(&a))
}

/// `fc-match`: the best match, or with `-s` all of them in order.
pub fn matches(args: impl IntoIterator<Item = String>) -> Result<String, String> {
    let a = parse(args, "%{=fcmatch}\n")?;
    #[cfg(windows)]
    return windows::matches(&a);
    #[cfg(not(windows))]
    Err(unsupported(&a))
}

#[cfg(not(windows))]
fn unsupported(_: &Args) -> String {
    "this program is for Windows; elsewhere fontconfig's own tools are used".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(a: &[&str]) -> Result<Args, String> {
        parse(a.iter().map(|s| s.to_string()), "D")
    }

    #[test]
    fn the_command_lines_sumi_uses() {
        assert_eq!(
            p(&["--format", "%{family}\\n"]).unwrap(),
            Args {
                format: "%{family}\\n".into(),
                sorted: false,
                pattern: None
            }
        );
        let a = p(&["--format", "F", "-s", "--", "Arial\\,x:weight=200"]).unwrap();
        assert!(a.sorted);
        assert_eq!(a.pattern.as_deref(), Some("Arial\\,x:weight=200"));
        // After `--` a pattern may start with a dash.
        assert_eq!(p(&["--", "-x"]).unwrap().pattern.as_deref(), Some("-x"));
        assert_eq!(p(&[]).unwrap().format, "D");
        assert!(p(&["--bogus"]).is_err() && p(&["--format"]).is_err());
    }
}
