//! Material Symbols in place of the kit's own icons.

use gpui_kit::assets::AllAssets;
use gpui_kit::{AssetSource, Result, SharedString};
use std::borrow::Cow;

// `fn material(name: &str) -> Option<&'static [u8]>`, from assets/icons/map.txt.
include!(concat!(env!("OUT_DIR"), "/icons.rs"));

/// Answers for the icons listed in `assets/icons/map.txt`, wherever the kit
/// or the pages use them, and leaves the others to the kit.
pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let name = path.strip_prefix("icons/").and_then(|name| name.strip_suffix(".svg"));
        match name.and_then(material) {
            Some(icon) => Ok(Some(Cow::Borrowed(icon))),
            None => AllAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        AllAssets.list(path)
    }
}
