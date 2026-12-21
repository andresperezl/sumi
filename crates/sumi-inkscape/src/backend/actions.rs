//! The allowlist for `inkscape.action.run`. Everything not named here is refused, so new
//! Inkscape actions stay denied until someone reviews them.

/// Actions that edit or query the loaded document. Excluded on purpose: file-*, export-*,
/// window-*, dialog-*, quit*, app-*, *-preferences, clipboard (copy/cut/paste-*), extensions
/// (last-effect*), process-spawning or file-writing verbs (element-a-open-link,
/// element-image-edit, selection-make-bitmap-copy, object-trace) and the print-and-exit verbs.
const ALLOWED: &[&str] = &[
    "clone",
    "clone-link",
    "clone-link-lpe",
    "clone-unlink",
    "clone-unlink-recursively",
    "delete",
    "delete-selection",
    "duplicate",
    "duplicate-transform",
    "edit-remove-filter",
    "fit-canvas-to-selection",
    "object-add-corners-lpe",
    "object-align",
    "object-align-text",
    "object-distribute",
    "object-distribute-text",
    "object-flip-horizontal",
    "object-flip-vertical",
    "object-rearrange",
    "object-release-clip",
    "object-release-mask",
    "object-remove-overlaps",
    "object-rotate-90-ccw",
    "object-rotate-90-cw",
    "object-set-attribute",
    "object-set-clip",
    "object-set-clip-group",
    "object-set-inverse-clip",
    "object-set-inverse-mask",
    "object-set-mask",
    "object-set-property",
    "object-star-turn-upright",
    "object-stroke-to-path",
    "object-to-guides",
    "object-to-marker",
    "object-to-path",
    "object-to-pattern",
    "object-unlink-clones",
    "page-fit-to-selection",
    "page-rotate",
    "path-break-apart",
    "path-combine",
    "path-cut",
    "path-difference",
    "path-division",
    "path-exclusion",
    "path-fill-between-paths",
    "path-flatten",
    "path-fracture",
    "path-intersection",
    "path-simplify",
    "path-split",
    "path-union",
    "pattern-to-object",
    "query-all",
    "query-height",
    "query-width",
    "query-x",
    "query-y",
    "remove-path-effect",
    "select",
    "select-all",
    "select-by-class",
    "select-by-element",
    "select-by-id",
    "select-by-selector",
    "select-clear",
    "select-invert",
    "select-list",
    "select-original",
    "selection-bottom",
    "selection-empty-backup",
    "selection-group",
    "selection-hide",
    "selection-link",
    "selection-lock",
    "selection-lower",
    "selection-raise",
    "selection-restore-backup",
    "selection-set-backup",
    "selection-stack-down",
    "selection-stack-up",
    "selection-top",
    "selection-ungroup",
    "selection-ungroup-pop",
    "selection-unhide",
    "selection-unhide-below",
    "selection-unlock",
    "selection-unlock-below",
    "swap-fill-and-stroke",
    "text-flow-into-frame",
    "text-flow-subtract-frame",
    "text-put-on-path",
    "text-unflow",
    "transform-grow",
    "transform-grow-step",
    "transform-reapply",
    "transform-remove",
    "transform-rotate",
    "transform-rotate-step",
    "transform-scale",
    "transform-translate",
    "unhide-all",
    "unlock-all",
    "unselect",
    "unselect-by-id",
];

/// Name part of `name[:args]`; None if the text is not a plain action name.
pub(crate) fn action_name(action: &str) -> Option<&str> {
    let name = action.split(':').next().unwrap_or("");
    let ok = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    ok.then_some(name)
}

pub(crate) fn name_allowed(name: &str) -> bool {
    ALLOWED.contains(&name)
}

/// Why this action line must not run, or None when it may.
pub(crate) fn refusal(action: &str) -> Option<String> {
    if action
        .chars()
        .any(|c| c == ';' || c.is_control() || c == '\u{2028}' || c == '\u{2029}')
    {
        return Some("actions must not contain ';' or control characters".into());
    }
    let Some(name) = action_name(action) else {
        return Some("not a plain action name".into());
    };
    if !name_allowed(name) {
        return Some(format!("{name} is not on the allowlist"));
    }
    if matches!(name, "object-set-attribute" | "object-set-property") {
        let arg = super::sanitize::lower_unescaped(action);
        for needle in [
            "href", "absref", "src", "url", "import", "base", "file:", "http", "data:", "image",
        ] {
            if arg.contains(needle) {
                return Some(format!(
                    "{name} may not set values that can load files or URLs ('{needle}')"
                ));
            }
        }
    }
    None
}

pub(crate) fn is_read_only(name: &str) -> bool {
    name.starts_with("query-")
        || name.starts_with("select")
        || name == "unselect"
        || name == "unselect-by-id"
        || name.starts_with("selection-set-backup")
        || name.starts_with("selection-restore-backup")
        || name.starts_with("selection-empty-backup")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_decisions() {
        for ok in [
            "select-by-id:a,b",
            "object-flip-horizontal",
            "path-union",
            "query-all",
            "transform-rotate:45",
        ] {
            assert!(refusal(ok).is_none(), "{ok}");
        }
        for bad in [
            "file-open:/etc/x",
            "file-close",
            "export-do",
            "export-filename:/tmp/x",
            "quit-immediate",
            "quit",
            "app.quit",
            "app-quit",
            "window-close",
            "dialog-open",
            "object-trace",
            "copy",
            "paste-style",
            "last-effect",
            "element-a-open-link",
            "element-image-edit",
            "selection-make-bitmap-copy",
            "action-list",
            " file-open:x",
            "FILE-OPEN:x",
            "select-all; file-open:/etc/x",
            "select-all\nfile-open:x",
            "object-set-attribute:xlink:href,/etc/passwd",
            "object-set-attribute:style,fill:url(file:///x)",
            "object-set-property:filter,url(http://x/y)",
            "",
            ":x",
        ] {
            assert!(refusal(bad).is_some(), "{bad}");
        }
        assert!(refusal("object-set-attribute:stroke-width,3").is_none());
    }
}
