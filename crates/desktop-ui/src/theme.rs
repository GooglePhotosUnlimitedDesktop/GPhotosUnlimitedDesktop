use domain::ThemeChoice;
use gpui_kit::component::{Theme, ThemeConfig, ThemeMode as KitMode, ThemeSet};
use gpui_kit::{Anchor, App, Window, WindowAppearance, px};
use gpui_kit_material::color::themes::{Contrast, ThemeId, ThemeMode};
use gpui_kit_material::color::{Color, ColorRole, Scheme};
use std::rc::Rc;

const THEMES: &str = include_str!("../themes/material.json");

fn configs() -> Vec<Rc<ThemeConfig>> {
    let set: ThemeSet = serde_json::from_str(THEMES).expect("the embedded themes are valid");
    set.themes.into_iter().map(Rc::new).collect()
}

/// The Material 3 baseline scheme. Pure black lowers its dark surfaces.
fn scheme(index: usize) -> Scheme {
    let mode = if index == 0 { ThemeMode::Light } else { ThemeMode::Dark };
    let scheme = ThemeId::Baseline.scheme(mode, Contrast::Standard);
    if index != 2 {
        return scheme;
    }
    [
        (ColorRole::SURFACE, 0x000000),
        (ColorRole::SURFACE_DIM, 0x000000),
        (ColorRole::SURFACE_CONTAINER_LOWEST, 0x000000),
        (ColorRole::SURFACE_CONTAINER_LOW, 0x0f0d13),
        (ColorRole::SURFACE_CONTAINER, 0x141218),
        (ColorRole::SURFACE_CONTAINER_HIGH, 0x211f26),
        (ColorRole::SURFACE_CONTAINER_HIGHEST, 0x2b2930),
    ]
    .into_iter()
    .fold(scheme, |scheme, (role, color)| scheme.with_role(role, Color::hex(color)))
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
    gpui_kit_material::theme::init_component_theme(scheme(index), 1., cx);
    // The kit's own colors, more than the ones the line above sets.
    let config = configs().swap_remove(index);
    Theme::update(cx, |theme| {
        theme.apply_config(&config);
        // On the top they would cover the buttons of the page.
        theme.notification.placement = Anchor::BottomRight;
        theme.notification.margins.bottom = px(42.);
    });
    Theme::change(if index == 0 { KitMode::Light } else { KitMode::Dark }, window, cx);
    cx.refresh_windows();
}
