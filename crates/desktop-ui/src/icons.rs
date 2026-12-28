//! Material Symbols in place of the kit's own icons.

use gpui_kit::assets::AllAssets;
use gpui_kit::{AssetSource, Result, SharedString};
use std::borrow::Cow;

// `material(name)`, from assets/icons/map.txt, and `symbol(name, filled)`.
include!(concat!(env!("OUT_DIR"), "/icons.rs"));

/// The dark logo, for light surfaces.
pub const LOGO_FOR_LIGHT: &str = "logo/dark.svg";
/// The light logo, for dark surfaces.
pub const LOGO_FOR_DARK: &str = "logo/light.svg";

/// The Material kit asks for `material-symbols/<style>/<name>/<fill>/...`.
fn from_path(path: &str) -> Option<&'static [u8]> {
    match path {
        LOGO_FOR_LIGHT => return Some(include_bytes!("../assets/logo-dark.svg")),
        LOGO_FOR_DARK => return Some(include_bytes!("../assets/logo-light.svg")),
        _ => {}
    }
    if let Some(symbol_path) = path.strip_prefix("material-symbols/") {
        let mut parts = symbol_path.split('/').skip(1);
        let (name, fill) = (parts.next()?, parts.next()?);
        return symbol(name, fill == "1").or_else(|| symbol(name, false));
    }
    material(path.strip_prefix("icons/")?.strip_suffix(".svg")?)
}

/// Answers for the icons listed in `assets/icons/map.txt`, wherever the kit
/// or the pages use them, and leaves the others to the kit.
pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match from_path(path) {
            Some(icon) => Ok(Some(Cow::Borrowed(icon))),
            None => AllAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        AllAssets.list(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit_material::icons::{IconName, Symbol};

    #[test]
    fn the_material_kit_finds_its_icons() {
        let named = ["search", "arrow_drop_down", "arrow_right"].map(|name| Symbol::named(name).unwrap());
        for symbol in IconName::ALL.iter().map(|icon| icon.symbol()).chain(named) {
            let path = symbol.icon().asset_path();
            assert!(from_path(&path).is_some(), "{path} is missing from map.txt");
        }
    }
}
