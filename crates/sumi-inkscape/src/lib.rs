//! Inkscape backend. Public API: [`InkscapeBackend::new`], [`action_allowed`],
//! [`sanitize_references`].

mod backend;

pub use backend::InkscapeBackend;

/// Whether inkscape.action.run may run this action (name without ":args").
/// Refused: file-*, export-* (use doc.export), window-*, dialog-*, quit*, app-*, *-preferences,
/// and anything not in Inkscape's headless action list.
pub fn action_allowed(name: &str) -> bool {
    backend::action_allowed(name)
}

/// Refuse documents that would make Inkscape read files outside `allowed_dirs` or the network:
/// external `href`/`xlink:href` on <image>, <use>, <feImage>, <script>, CSS `url()`/`@import`
/// in style attributes and <style>, and DOCTYPE external entities. `#frag` and `data:` are
/// always allowed. Relative references resolve against `base_dir`. Returns the offending
/// references (empty = safe).
pub fn sanitize_references(
    svg: &str,
    base_dir: Option<&std::path::Path>,
    allowed_dirs: &[std::path::PathBuf],
) -> Vec<String> {
    backend::sanitize_references(svg, base_dir, allowed_dirs)
}
