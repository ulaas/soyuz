//! The Soyuz design system: tokens, egui style export, fonts and icons.

pub mod accent;
pub mod apply;
pub mod font;
pub mod font_fallback;
pub mod fonts;
pub mod icons;
pub mod library;
pub mod sysfonts;
pub mod themes;
pub mod tokens;

use egui::{Context, Theme};
use soyuz_core::config::{Appearance, FontRoleKind, Fonts};

pub use apply::{ThemeOptions, preference_from_config};
pub use tokens::{ORBIT_DARK, ORBIT_HC_DARK, ORBIT_HC_LIGHT, ORBIT_LIGHT, Palette, Tokens};

/// The active palette for the context's current theme (set by [`install`]).
pub fn palette(ctx: &Context) -> Palette {
    ctx.data(|d| d.get_temp::<Palettes>(palettes_id())).map_or_else(
        || if ctx.theme() == Theme::Dark { ORBIT_DARK.clone() } else { ORBIT_LIGHT.clone() },
        |p| if ctx.theme() == Theme::Dark { p.dark } else { p.light },
    )
}

#[derive(Clone)]
struct Palettes {
    dark: Palette,
    light: Palette,
}

/// Fonts + styles for both themes from `[appearance]`, `[fonts]` and `[theme.colors]`.
/// Returns warnings for invalid color overrides and missing fonts.
pub fn install(
    ctx: &Context,
    appearance: &Appearance,
    font_roles: &Fonts,
    overrides: &std::collections::BTreeMap<String, String>,
) -> Vec<String> {
    font_fallback::configure(ctx, appearance.fallback_fonts, appearance.color_emoji, font_roles);
    library::start(ctx);
    let font_warnings = fonts::install(ctx, font_roles);
    let (mut dark, mut light, mut warnings) = resolve(appearance);
    warnings.extend(dark.apply_overrides(overrides));
    warnings.extend(font_warnings);
    // The same overrides apply to both palettes; report problems only once.
    let _ = light.apply_overrides(overrides);
    let (mut dark, mut light) = (Palette::from_tokens(&dark), Palette::from_tokens(&light));
    if crate::ui::native_chrome::backdrop_active() {
        // A Windows 11 system backdrop shows through the window-level fills.
        dark.translucent();
        light.translucent();
    }
    let opts = ThemeOptions {
        preference: preference_from_config(&appearance.theme),
        dark: dark.clone(),
        light: light.clone(),
        font_size: appearance.font_size,
        ui_offset: font_roles.role(FontRoleKind::Ui).offset(),
        semibold_offset: font_roles.role(FontRoleKind::UiSemibold).offset(),
        code_offset: font_roles.role(FontRoleKind::Code).offset(),
        reduced_motion: appearance.reduced_motion,
        kinetic_scrolling: appearance.kinetic_scrolling,
        rubber_band: appearance.rubber_band,
        ui_scale: appearance.ui_scale,
        density: appearance.density,
        high_contrast: appearance.high_contrast,
        text_gamma: [font_roles.text_gamma(true), font_roles.text_gamma(false)],
    };
    set_reduced_motion(ctx, appearance.reduced_motion);
    tokens::radius::set_scale(dark.radius_scale);
    font::configure(
        appearance.font_size,
        opts.ui_offset,
        opts.semibold_offset,
        opts.code_offset,
        font_roles.role(FontRoleKind::Numbers).offset(),
    );
    apply::apply(ctx, &opts);
    ctx.data_mut(|d| d.insert_temp(palettes_id(), Palettes { dark, light }));
    warnings.dedup();
    warnings
}

/// The dark and light palettes for `[appearance]` (color theme, high contrast, accent),
/// before `[theme.colors]` overrides, as toolkit-free tokens
/// ([`soyuz_appcore::theme::resolve_base`] with the live theme library and OS accent).
/// Returns warnings for unknown themes / accents.
pub fn resolve(appearance: &Appearance) -> (Tokens, Tokens, Vec<String>) {
    let find = |id: &str| {
        library::ensure_loaded(id);
        library::find(id)
    };
    soyuz_appcore::theme::resolve_base(appearance, &find, library::os_accent().map(tokens::rgba8))
}

fn palettes_id() -> egui::Id {
    egui::Id::unique("soyuz.theme.palettes")
}

fn motion_id() -> egui::Id {
    egui::Id::unique("soyuz.theme.reduced_motion")
}

/// Remember `[appearance] reduced_motion` for [`anim`].
pub fn set_reduced_motion(ctx: &Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(motion_id(), on));
}

/// Whether animations are disabled (`[appearance] reduced_motion`).
pub fn reduced_motion(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(motion_id())).unwrap_or(false)
}

/// An animation duration that respects reduced motion (0 = jump to the end state).
pub fn anim(ctx: &Context, secs: f32) -> f32 {
    if reduced_motion(ctx) { 0.0 } else { secs }
}

/// Animations keyed per window. egui keeps one animation table for all viewports, and
/// the app's windows draw the same widgets under the same ids (the title bar's caption
/// buttons, tabs, sidebar rows…), so with `Context::animate_*` directly two windows drive
/// one entry in turn: a hover in one window lights the other up, or the two targets
/// cancel and no hover shows at all. These mix the current viewport into the id.
/// Use them instead of `Context::animate_bool_with_time` / `animate_value_with_time`.
pub trait WindowAnim {
    /// [`Context::animate_bool_with_time`] for the current window.
    fn anim_bool(&self, id: egui::Id, on: bool, secs: f32) -> f32;
    /// [`Context::animate_value_with_time`] for the current window.
    fn anim_value(&self, id: egui::Id, target: f32, secs: f32) -> f32;
}

impl WindowAnim for Context {
    fn anim_bool(&self, id: egui::Id, on: bool, secs: f32) -> f32 {
        self.animate_bool_with_time(window_anim_id(self, id), on, secs)
    }

    fn anim_value(&self, id: egui::Id, target: f32, secs: f32) -> f32 {
        self.animate_value_with_time(window_anim_id(self, id), target, secs)
    }
}

fn window_anim_id(ctx: &Context, id: egui::Id) -> egui::Id {
    id.with(ctx.viewport_id())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One frame of viewport `vp` returning what `f` computed.
    fn frame(ctx: &Context, vp: egui::ViewportId, time: f64, f: impl Fn(&Context) -> f32) -> f32 {
        let mut out = 0.0;
        let viewports = std::iter::once((vp, egui::ViewportInfo::default())).collect();
        let input = egui::RawInput { viewport_id: vp, viewports, time: Some(time), ..Default::default() };
        let mut full = ctx.run_ui(input, |ui| out = f(ui.ctx()));
        full.textures_delta.clear();
        out
    }

    #[test]
    fn window_animations_do_not_share_state() {
        let ctx = Context::default();
        let id = egui::Id::unique("caption.max.h");
        let other = egui::ViewportId::from_hash_of("window 2");
        // Hovered in the main window, not in the other one: each starts at its own value
        // and neither drags the other.
        assert_eq!(frame(&ctx, egui::ViewportId::ROOT, 0.0, |c| c.anim_bool(id, true, 1.0)), 1.0);
        assert_eq!(frame(&ctx, other, 0.0, |c| c.anim_bool(id, false, 1.0)), 0.0);
        assert_eq!(frame(&ctx, egui::ViewportId::ROOT, 0.1, |c| c.anim_bool(id, true, 1.0)), 1.0);
        assert_eq!(frame(&ctx, other, 0.1, |c| c.anim_value(id, 0.0, 1.0)), 0.0);
    }
}
