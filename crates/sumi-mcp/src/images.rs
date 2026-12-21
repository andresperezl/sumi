//! Image attachment: downscale a preview and return it as an MCP image block.

use base64::Engine;
use serde_json::{Value, json};
use std::path::Path;
use sumi_protocol::SumiResult;

/// Clients reject or shrink images beyond about these limits.
const MAX_FULL_SIDE: u32 = 2000;
const MAX_FULL_BYTES: usize = 3_700_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Attach {
    Small,
    Full,
    None,
}

impl Attach {
    fn max_side(self) -> u32 {
        if self == Attach::Full {
            MAX_FULL_SIDE
        } else {
            768
        }
    }

    pub fn parse(v: Option<&Value>) -> Attach {
        match v.and_then(Value::as_str) {
            Some("none") => Attach::None,
            Some("full") => Attach::Full,
            _ => Attach::Small,
        }
    }
}

pub fn image_block(path: &Path, attach: Attach) -> SumiResult<Value> {
    let mut side = attach.max_side();
    let lossy = attach == Attach::Small;
    let (mut bytes, mut mime) = sumi_imaging::attachment(path, side, lossy)?;
    while bytes.len() > MAX_FULL_BYTES && side > 768 {
        side = side * 3 / 4;
        (bytes, mime) = sumi_imaging::attachment(path, side, lossy)?;
    }
    Ok(json!({
        "type": "image",
        "mimeType": mime,
        "data": base64::engine::general_purpose::STANDARD.encode(bytes),
    }))
}
