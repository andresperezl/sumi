mod common;
pub mod gimp;
pub mod inkscape;
pub mod local;
pub mod session;

pub use common::{GIMP_INTERPOLATION, GIMP_LAYER_MODES};

pub fn all() -> Vec<crate::schema::CommandSpec> {
    let mut v = session::specs();
    v.extend(gimp::specs());
    v.extend(inkscape::specs());
    v.extend(local::specs());
    v
}
