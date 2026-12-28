use domain::ThemeChoice;
use gpui_kit::component::{Theme, ThemeConfig, ThemeMode, ThemeSet};
use gpui_kit::{App, Window, WindowAppearance};
use std::rc::Rc;

const THEMES: &str = include_str!("../themes/photon.json");

fn configs() -> Vec<Rc<ThemeConfig>> {
    let set: ThemeSet = serde_json::from_str(THEMES).expect("the embedded themes are valid");
    set.themes.into_iter().map(Rc::new).collect()
}

/// Applies the chosen theme to every window.
pub fn apply(choice: ThemeChoice, window: Option<&mut Window>, cx: &mut App) {
    let system_dark = match window.as_ref().map(|w| w.appearance()).unwrap_or_else(|| cx.window_appearance()) {
        WindowAppearance::Dark | WindowAppearance::VibrantDark => true,
        WindowAppearance::Light | WindowAppearance::VibrantLight => false,
    };
    let index = match choice {
        ThemeChoice::Light => 0,
        ThemeChoice::Dark => 1,
        ThemeChoice::Black => 2,
        ThemeChoice::System => usize::from(system_dark),
    };
    let config = configs().swap_remove(index);
    Theme::update(cx, |theme| theme.apply_config(&config));
    Theme::change(if index == 0 { ThemeMode::Light } else { ThemeMode::Dark }, window, cx);
    cx.refresh_windows();
}
