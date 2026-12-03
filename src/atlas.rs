//! Sprite atlases: `assets/<sheet>.atlas.json` (docs/sprites.md). Its own
//! file, apart from src/draw.rs, so crates/fuzz-cases can fuzz it.

use crate::node::nums;
use serde_json::Value;
use std::collections::HashMap;

/// A named part of a sprite sheet, from `assets/<sheet>.atlas.json`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    /// x y w h in pixels of the sheet.
    pub rect: [f32; 4],
    /// The point (0..1 of the region's size) that lands on the command's x y.
    pub pivot: Option<[f32; 2]>,
    /// Nine-slice borders left top right bottom in pixels, used when a
    /// sprite command draws the region without its own `slice`.
    pub slice: Option<[f32; 4]>,
}

/// Parse an atlas file: `{"regions": {"name": [x y w h] | {"rect": [x y w h], "pivot": [px py], "slice": [l t r b]}}}`.
pub fn parse_atlas(v: &Value) -> Result<HashMap<String, Region>, String> {
    let regions = v
        .get("regions")
        .and_then(Value::as_object)
        .ok_or("needs a \"regions\" map")?;
    let mut out = HashMap::new();
    for (name, r) in regions {
        let (rect, pivot, slice) = match r {
            Value::Object(m) => (
                m.get("rect"),
                m.get("pivot"),
                m.get("slice").filter(|v| !v.is_null()),
            ),
            _ => (Some(r), None, None),
        };
        let [x, y, w, h] = nums(rect)[..] else {
            return Err(format!("region {name:?} needs [x y w h]"));
        };
        let pivot = match pivot {
            None => None,
            Some(p) => match nums(Some(p))[..] {
                [px, py] => Some([px, py]),
                _ => return Err(format!("region {name:?}: pivot needs [px py]")),
            },
        };
        let slice = match slice {
            None => None,
            Some(v) => match nums(Some(v))[..] {
                [l, t, r, b] => Some([l, t, r, b]),
                _ => {
                    return Err(format!(
                        "region {name:?}: slice needs [left top right bottom]"
                    ));
                }
            },
        };
        out.insert(
            name.clone(),
            Region {
                rect: [x, y, w, h],
                pivot,
                slice,
            },
        );
    }
    Ok(out)
}
