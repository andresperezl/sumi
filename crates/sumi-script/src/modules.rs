//! ES module resolution and loading, confined to the script root and `module_paths`.

use crate::state::Shared;
use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::{Ctx, Error, Module, Result};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use sumi_core::paths::normalize;
use sumi_protocol::SumiError;

const MAX_MODULE_BYTES: u64 = 16 << 20;
const NONCE_MARK: &str = "?r=";

pub fn tag_name(path: &Path, nonce: u64) -> String {
    format!("{}{NONCE_MARK}{nonce}", path.display())
}

pub fn untag(name: &str) -> &str {
    match name.rfind(NONCE_MARK) {
        Some(i)
            if name[i + NONCE_MARK.len()..]
                .bytes()
                .all(|b| b.is_ascii_digit()) =>
        {
            &name[..i]
        }
        _ => name,
    }
}

/// Remove `?r=N` suffixes from text such as stack traces.
pub fn scrub(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(NONCE_MARK) {
        out.push_str(&rest[..i]);
        let after = &rest[i + NONCE_MARK.len()..];
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            out.push_str(NONCE_MARK);
        }
        rest = &after[digits..];
    }
    out.push_str(rest);
    out
}

fn allowed(path: &Path, root: &Option<PathBuf>, module_paths: &[PathBuf]) -> bool {
    root.iter()
        .chain(module_paths.iter())
        .any(|d| sumi_core::paths::inside(path, d))
}

fn has_ext(p: &Path) -> bool {
    matches!(p.extension().and_then(|e| e.to_str()), Some("js" | "mjs"))
}

fn resolve_spec(
    shared: &Shared,
    base: &str,
    spec: &str,
) -> std::result::Result<PathBuf, SumiError> {
    let relative = spec == "." || spec == ".." || spec.starts_with("./") || spec.starts_with("../");
    let mut candidates: Vec<PathBuf> = Vec::new();
    let (root, module_paths) = {
        let run = shared.run.borrow();
        let m = &run
            .as_ref()
            .ok_or_else(|| SumiError::internal("no script run is active"))?
            .modules;
        (m.root.clone(), m.module_paths.clone())
    };
    if relative {
        let base = untag(base);
        if Path::new(base).is_absolute()
            && let Some(dir) = Path::new(base).parent()
        {
            candidates.push(normalize(&dir.join(spec)));
        }
        for d in root.iter().chain(module_paths.iter()) {
            candidates.push(normalize(&d.join(spec)));
        }
    } else if spec.starts_with('/') || Path::new(spec).is_absolute() {
        candidates.push(normalize(Path::new(spec)));
    } else {
        // A file name is far more often a forgotten ./ than a package.
        let file = spec.ends_with(".js") || spec.ends_with(".mjs");
        let example = if file && !spec.contains(':') {
            spec
        } else {
            "helper.js"
        };
        return Err(SumiError::unsupported(format!(
            "cannot import '{spec}': bare specifiers (packages, node:, https:) are not available"
        ))
        .with_hint(format!(
            "Import './{example}': every import starts with ./ or ../, also for files in root or module_paths."
        )));
    }
    let mut outside: Option<PathBuf> = None;
    for c in candidates {
        sumi_core::paths::refuse(spec, &c)?;
        let mut tries = vec![c.clone()];
        if !has_ext(&c) {
            for ext in ["js", "mjs"] {
                let mut s = c.clone().into_os_string();
                s.push(format!(".{ext}"));
                tries.push(PathBuf::from(s));
            }
        }
        for t in tries {
            let Ok(real) = sumi_core::paths::canonical(&t) else {
                continue;
            };
            if !real.is_file() {
                continue;
            }
            if allowed(&real, &root, &module_paths) {
                return Ok(real);
            }
            outside.get_or_insert(real);
        }
    }
    match outside {
        Some(real) => Err(SumiError::permission(format!(
            "import '{spec}' resolves to {} which is outside the script root and module_paths",
            real.display()
        ))),
        None => Err(SumiError::not_found(format!(
            "cannot find module '{spec}' (imported from {})",
            untag(base)
        ))),
    }
}

pub struct SumiResolver(pub Rc<Shared>);

impl Resolver for SumiResolver {
    fn resolve<'js>(
        &mut self,
        _ctx: &Ctx<'js>,
        base: &str,
        name: &str,
        _attributes: Option<ImportAttributes<'js>>,
    ) -> Result<String> {
        match resolve_spec(&self.0, base, name) {
            Ok(real) => {
                let nonce = self
                    .0
                    .with_run(|r| r.modules.nonce)
                    .map_err(|_| Error::new_resolving(base, name))?;
                Ok(tag_name(&real, nonce))
            }
            Err(e) => {
                let msg = format!("{}: {}", e.code, e.message);
                *self.0.module_error.borrow_mut() = Some(e);
                Err(Error::new_resolving_message(untag(base), name, msg))
            }
        }
    }
}

pub struct SumiLoader(pub Rc<Shared>);

impl Loader for SumiLoader {
    fn load<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        name: &str,
        _attributes: Option<ImportAttributes<'js>>,
    ) -> Result<rquickjs::Module<'js, rquickjs::module::Declared>> {
        let fail = |e: SumiError| {
            let msg = format!("{}: {}", e.code, e.message);
            *self.0.module_error.borrow_mut() = Some(e);
            Error::new_loading_message(untag(name), msg)
        };
        let path = PathBuf::from(untag(name));
        let (root, module_paths) = self
            .0
            .with_run(|r| (r.modules.root.clone(), r.modules.module_paths.clone()))
            .map_err(fail)?;
        let real = sumi_core::paths::canonical(&path)
            .map_err(|e| fail(SumiError::not_found(format!("{}: {e}", path.display()))))?;
        if !has_ext(&real) || !allowed(&real, &root, &module_paths) {
            return Err(fail(SumiError::permission(format!(
                "module {} is not a .js/.mjs file under the script root or module_paths",
                real.display()
            ))));
        }
        let meta = std::fs::metadata(&real)
            .map_err(|e| fail(SumiError::io(format!("{}: {e}", real.display()))))?;
        if meta.len() > MAX_MODULE_BYTES {
            return Err(fail(SumiError::resource(format!(
                "module {} is larger than {MAX_MODULE_BYTES} bytes",
                real.display()
            ))));
        }
        let source = std::fs::read(&real)
            .map_err(|e| fail(SumiError::io(format!("{}: {e}", real.display()))))?;
        self.0
            .modules_loaded
            .set(self.0.modules_loaded.get().saturating_add(1));
        Module::declare(ctx.clone(), name, source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_roundtrip_and_scrub() {
        let n = tag_name(Path::new("/a/h.js"), 12);
        assert_eq!(untag(&n), "/a/h.js");
        assert_eq!(
            scrub("at f (/a/h.js?r=12:3:4)\nat g (?r=x)"),
            "at f (/a/h.js:3:4)\nat g (?r=x)"
        );
    }
}
