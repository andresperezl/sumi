//! GIMP backend: the Rust side here, the Python bridge in `bridge/`.
//!
//! Public API: [`GimpBackend::new`], [`BRIDGE_FILES`], [`BRIDGE_PACKAGE`],
//! [`gimp_console_args`].

mod backend;

pub use backend::GimpBackend;

/// Python package name the bridge files live in.
pub const BRIDGE_PACKAGE: &str = "sumi_bridge";

/// Every bridge file as (path relative to the bridge dir, contents). The daemon writes these to
/// `RuntimeLayout::bridge_dir(build)` before starting GIMP.
pub const BRIDGE_FILES: &[(&str, &str)] = &[
    (
        "sumi_bridge/__init__.py",
        include_str!("../bridge/sumi_bridge/__init__.py"),
    ),
    (
        "sumi_bridge/server.py",
        include_str!("../bridge/sumi_bridge/server.py"),
    ),
    (
        "sumi_bridge/util.py",
        include_str!("../bridge/sumi_bridge/util.py"),
    ),
    (
        "sumi_bridge/ops_doc.py",
        include_str!("../bridge/sumi_bridge/ops_doc.py"),
    ),
    (
        "sumi_bridge/ops_image.py",
        include_str!("../bridge/sumi_bridge/ops_image.py"),
    ),
    (
        "sumi_bridge/ops_layer.py",
        include_str!("../bridge/sumi_bridge/ops_layer.py"),
    ),
    (
        "sumi_bridge/ops_text.py",
        include_str!("../bridge/sumi_bridge/ops_text.py"),
    ),
    (
        "sumi_bridge/ops_select.py",
        include_str!("../bridge/sumi_bridge/ops_select.py"),
    ),
    (
        "sumi_bridge/ops_path.py",
        include_str!("../bridge/sumi_bridge/ops_path.py"),
    ),
    (
        "sumi_bridge/ops_draw.py",
        include_str!("../bridge/sumi_bridge/ops_draw.py"),
    ),
    (
        "sumi_bridge/ops_filter.py",
        include_str!("../bridge/sumi_bridge/ops_filter.py"),
    ),
    (
        "sumi_bridge/ops_color.py",
        include_str!("../bridge/sumi_bridge/ops_color.py"),
    ),
    (
        "sumi_bridge/ops_pixels.py",
        include_str!("../bridge/sumi_bridge/ops_pixels.py"),
    ),
    (
        "sumi_bridge/ops_pdb.py",
        include_str!("../bridge/sumi_bridge/ops_pdb.py"),
    ),
];

/// Arguments for gimp-console (after the binary) that start the bridge from `bridge_dir`.
/// Verified on GIMP 3.2.8: console mode, no GUI, batch Python, quit when the bridge returns.
/// The caller sets GIMP3_DIRECTORY to the session's profile copy and SUMI_BRIDGE_SOCK.
pub fn gimp_console_args(bridge_dir: &std::path::Path) -> Vec<String> {
    let dir = bridge_dir
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('\'', "\\'");
    vec![
        "-i".into(),
        "-n".into(),
        "--no-splash".into(),
        "-c".into(),
        "--batch-interpreter=python-fu-eval".into(),
        "-b".into(),
        format!(
            "import sys; sys.path.insert(0, '{dir}'); import sumi_bridge.server as s; s.main()"
        ),
        "--quit".into(),
    ]
}
