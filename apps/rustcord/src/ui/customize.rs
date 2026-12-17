//! Settings → Customize: your own accent colour, wallpaper, font and corners
//! on top of whichever theme is on, and looks saved to switch between.

use super::button::{Button, Size};
use super::settings::{note, secondary_button, section, side_row};
use super::ui_theme::UiTheme;
use super::settings::marks_slider;
use super::voice_menu::{slider_row, slider_row_fmt};
use crate::app::RustCord;
use crate::features::LocalPrefs;
use crate::style::{bold_font, Theme};
use eframe::egui::{self, Align, Color32, Frame, Layout, RichText, TextEdit, Ui};

/// Starts the name a file from this PC goes by among the wallpapers
/// (`look:<blur>:<path>`). A theme can't name one: its are https:// only.
pub const LOCAL: &str = "look:";

/// `LocalPrefs::theme_color` with your own gradient (Background Gradient) on.
pub const CUSTOM_GRADIENT: &str = "custom";

/// Most colours a gradient takes (Discord's custom themes stop at 5 too).
const GRADIENT_MAX: usize = 5;

/// The text sizes the channel list offers (px), as Accessibility's chat ones.
const TEXT_SIZES: [f32; 7] = [12.0, 14.0, 15.0, 16.0, 18.0, 20.0, 24.0];

/// The middle of the corners slider: every corner as RustCord draws it.
const CORNERS_NORMAL: f32 = 50.0;

/// Up to this short side (px) a box is a control, which can become a pill.
const CONTROL_MAX: f32 = 44.0;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Look {
    /// None: the theme's.
    pub accent: Option<[u8; 3]>,
    /// A picture's, animation's or video's path on this PC.
    pub wallpaper: Option<String>,
    /// How much the wallpaper is darkened and blurred, in percent.
    pub dim: f32,
    pub blur: f32,
    /// An installed or added font's family name (None: the theme's, or gg sans).
    pub font: Option<String>,
    /// 0 square, 50 as RustCord draws them, 100 as round as they go.
    pub corners: f32,
    /// Your own background gradient, shown while the colour theme is
    /// [`CUSTOM_GRADIENT`]: its colours in order, its direction (CSS degrees)
    /// and how strongly it shows through (Discord's base mix, 0–100).
    pub gradient: Vec<[u8; 3]>,
    pub gradient_angle: f32,
    pub gradient_strength: f32,
    /// Channel list text sizes (px): text channels and threads, voice
    /// channels, and the people in voice channels.
    pub text_channel_size: f32,
    pub voice_channel_size: f32,
    pub voice_user_size: f32,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            accent: None,
            wallpaper: None,
            dim: 30.0,
            blur: 0.0,
            font: None,
            corners: CORNERS_NORMAL,
            gradient: vec![[0x58, 0x65, 0xf2], [0xeb, 0x45, 0x9e]],
            gradient_angle: 135.0,
            gradient_strength: 85.0,
            text_channel_size: 16.0,
            voice_channel_size: 16.0,
            voice_user_size: 14.0,
        }
    }
}

impl Look {
    pub fn gradient_colors(&self) -> Vec<Color32> {
        self.gradient.iter().map(|&[r, g, b]| Color32::from_rgb(r, g, b)).collect()
    }

    pub fn wallpaper_key(&self) -> Option<String> {
        self.wallpaper.as_ref().map(|path| format!("{LOCAL}{:.0}:{path}", self.blur.clamp(0.0, 100.0)))
    }
}

/// A look kept under a name, with the theme it was made on.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SavedLook {
    pub name: String,
    pub base: String,
    pub theme_color: Option<String>,
    pub ui_theme: UiTheme,
    pub see_through: f32,
    pub look: Look,
}

/// The wallpaper, darkened, behind everything.
pub fn paint_dim(ctx: &egui::Context, look: &Look) {
    if look.wallpaper.is_some() {
        let alpha = (look.dim.clamp(0.0, 100.0) * 2.55).round() as u8;
        ctx.layer_painter(egui::LayerId::background()).rect_filled(ctx.screen_rect(), 0.0, Color32::from_black_alpha(alpha));
    }
}

/// Redraws this frame's corners as round as the look asks: one pass over the
/// finished shapes, like `ui_theme::round_into_pills`.
// ponytail: boxes drawn as meshes (panels under a Nitro gradient) keep their
// corners; they'd need the roundness passed to the code that builds them.
pub fn round_corners(ctx: &egui::Context, corners: f32) {
    if corners == CORNERS_NORMAL {
        return;
    }
    let mut layers: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
    if !layers.contains(&egui::LayerId::background()) {
        layers.push(egui::LayerId::background());
    }
    ctx.graphics_mut(|g| {
        for layer in layers {
            let list = g.entry(layer);
            for i in 0..list.next_idx().0 {
                list.mutate_shape(egui::layers::ShapeIdx(i), |s| round_shape(&mut s.shape, corners));
            }
        }
    });
}

fn round_shape(shape: &mut egui::Shape, corners: f32) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter_mut().for_each(|s| round_shape(s, corners)),
        egui::Shape::Rect(r) => {
            let (w, h) = (r.rect.width(), r.rect.height());
            let (short, long) = (w.min(h), w.max(h));
            let c = r.rounding;
            let checkbox = long < 26.0 && long - short < 4.0;
            let control = short <= CONTROL_MAX && !checkbox && r.fill_texture_id == egui::TextureId::default() && c == egui::Rounding::same(c.nw);
            let round = |was| rounded(was, short, control, corners);
            r.rounding = egui::Rounding { nw: round(c.nw), ne: round(c.ne), sw: round(c.sw), se: round(c.se) };
        }
        _ => {}
    }
}

/// A corner of `was` px on a box `short` px across. Square corners join
/// something and full circles and pills (avatars, badges, switches) are meant
/// to be round: both stay.
fn rounded(was: f32, short: f32, control: bool, corners: f32) -> f32 {
    let full = short / 2.0;
    if was <= 0.0 || was >= full - 0.5 {
        return was;
    }
    let k = corners.clamp(0.0, 100.0) / CORNERS_NORMAL;
    if k <= 1.0 {
        was * k
    } else if control {
        was + (full - was) * (k - 1.0)
    } else {
        (was * k).min(full)
    }
}

/// Buttons write in white on the accent: is that readable (WCAG's 3:1 for
/// large text and controls)?
fn white_readable_on(accent: Color32) -> bool {
    let c = egui::Rgba::from(accent);
    let luminance = 0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b();
    1.05 / (luminance + 0.05) >= 3.0
}

/// What's written or drawn in white on a box of a light accent, in near-black
/// instead: one pass over the finished shapes, like [`round_corners`].
// ponytail: dark themes only. In the Light theme white text also lies on
// pictures over white panels, which this can't tell apart; it has the warning.
pub fn ink_on_light_accent(ctx: &egui::Context, t: &crate::style::Theme) {
    if t.light || white_readable_on(t.accent) {
        return;
    }
    let layers: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
    ctx.graphics_mut(|g| {
        for layer in layers {
            let list = g.entry(layer);
            let mut boxes = Vec::new();
            for i in 0..list.next_idx().0 {
                list.mutate_shape(egui::layers::ShapeIdx(i), |s| ink_shape(&mut s.shape, s.clip_rect, &mut boxes));
            }
        }
    });
}

/// `boxes`: the light boxes so far, and the ones drawn over them.
fn ink_shape(shape: &mut egui::Shape, clip: egui::Rect, boxes: &mut Vec<(egui::Rect, bool)>) {
    // White, or white fading, as near-black; None for any other colour.
    let ink = |c: Color32| {
        let white = c.a() > 0 && c.r() == c.a() && c.g() == c.a() && c.b() == c.a();
        white.then(|| Color32::from_rgb(0x1a, 0x1a, 0x1e).gamma_multiply(c.a() as f32 / 255.0))
    };
    let on_light = |p: egui::Pos2, boxes: &[(egui::Rect, bool)]| boxes.iter().rev().find(|(r, _)| r.contains(p)).is_some_and(|(_, light)| *light);
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter_mut().for_each(|s| ink_shape(s, clip, boxes)),
        egui::Shape::Rect(r) if r.fill.a() > 200 && r.fill_texture_id == egui::TextureId::default() => {
            let (seen, light) = (r.rect.intersect(clip), !white_readable_on(r.fill));
            if seen.is_positive() && (light || boxes.iter().any(|(b, _)| b.intersects(seen))) {
                boxes.push((seen, light));
            }
        }
        egui::Shape::Text(text) if text.override_text_color.is_none() => {
            let shown = |c: Color32| if c == Color32::PLACEHOLDER { text.fallback_color } else { c };
            let mut colors = text.galley.job.sections.iter().map(|s| ink(shown(s.format.color)));
            if let Some(Some(dark)) = colors.next() {
                if colors.all(|c| c.is_some()) && on_light(text.visual_bounding_rect().center(), boxes) {
                    text.override_text_color = Some(dark);
                }
            }
        }
        egui::Shape::Circle(c) => {
            // (Its top too: a slider's knob is centred on a thin bar, not on a box.)
            let top = c.center - egui::vec2(0.0, c.radius);
            if let Some(dark) = ink(c.fill).filter(|_| on_light(c.center, boxes) && on_light(top, boxes)) {
                c.fill = dark;
            }
        }
        egui::Shape::LineSegment { points, stroke } => {
            if let egui::epaint::ColorMode::Solid(c) = &mut stroke.color {
                if let Some(dark) = ink(*c).filter(|_| on_light(points[0] + (points[1] - points[0]) / 2.0, boxes)) {
                    *c = dark;
                }
            }
        }
        egui::Shape::Path(path) => {
            let at = path.points.first().copied().unwrap_or_default();
            if let egui::epaint::ColorMode::Solid(c) = &mut path.stroke.color {
                if let Some(dark) = ink(*c).filter(|_| on_light(at, boxes)) {
                    *c = dark;
                }
            }
        }
        _ => {}
    }
}

/// Saves the look in use, over an earlier one of that name.
fn keep_look(prefs: &mut LocalPrefs, base: &str, name: &str) {
    let saved = SavedLook {
        name: name.to_string(),
        base: base.to_string(),
        theme_color: prefs.theme_color.clone(),
        ui_theme: prefs.ui_theme,
        see_through: prefs.glass_transparency,
        look: prefs.look.clone(),
    };
    match prefs.looks.iter_mut().find(|l| l.name == name) {
        Some(old) => *old = saved,
        None => prefs.looks.push(saved),
    }
}

fn wear_look(prefs: &mut LocalPrefs, saved: SavedLook) {
    // (Following Windows would change the theme back.)
    prefs.theme_follow_device = false;
    if saved.base != "light" {
        prefs.theme_dark = saved.base;
    }
    prefs.look = saved.look;
    prefs.theme_color = saved.theme_color;
    prefs.ui_theme = saved.ui_theme;
    prefs.glass_transparency = saved.see_through;
}

impl RustCord {
    pub(super) fn customize_tab(&mut self, ui: &mut Ui, t: &Theme) {
        // `apply`: the theme has to be made again. `save`: write it down
        // (a slider only once it's let go).
        let (mut apply, mut save) = (false, false);

        section(ui, t, 0, "Accent Colour");
        let chosen = self.prefs.look.accent;
        let mut rgb = chosen.unwrap_or([self.theme.accent.r(), self.theme.accent.g(), self.theme.accent.b()]);
        side_row(ui, t, "Accent colour", "Buttons, switches, links to people and everything else Discord paints blurple.", false, 200.0, |ui| {
            ui.spacing_mut().interact_size = egui::vec2(56.0, 32.0);
            if egui::color_picker::color_edit_button_srgb(ui, &mut rgb).changed() {
                self.prefs.look.accent = Some(rgb);
                // (RGB turns the accent by itself.)
                if self.prefs.theme_color.as_deref() == Some(crate::rgb::CHOICE) {
                    self.prefs.theme_color = Some("none".into());
                }
                (apply, save) = (true, true);
            }
            if chosen.is_some() && Button::secondary("Reset").size(Size::Sm).show(ui, t).clicked() {
                self.prefs.look.accent = None;
                (apply, save) = (true, true);
            }
        });
        if t.light && chosen.is_some_and(|[r, g, b]| !white_readable_on(Color32::from_rgb(r, g, b))) {
            note(ui, t, "This colour is light, so the white text on buttons will be hard to read.");
        }

        section(ui, t, 1, "Background Gradient");
        (apply, save) = self.gradient_editor(ui, t, apply, save);

        section(ui, t, 2, "Wallpaper");
        note(ui, t, "A picture, GIF or video from this PC behind all of Discord+, in place of a theme's own. Videos play without sound, and everything stands still while Discord+ isn't in front.");
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if secondary_button(ui, t, "Choose a File…").clicked() {
                let kinds = [&super::server_settings::IMAGE_EXTS[..], &crate::wallpaper::VIDEO_EXTS].concat();
                let dialog = rfd::FileDialog::new().set_title(crate::i18n::tr("Choose a Wallpaper")).add_filter(crate::i18n::tr("Pictures, GIFs and Videos"), &kinds);
                if let Some(path) = dialog.pick_file() {
                    self.prefs.look.wallpaper = Some(path.to_string_lossy().into_owned());
                    (apply, save) = (true, true);
                }
            }
            if self.prefs.look.wallpaper.is_some() && secondary_button(ui, t, "Remove").clicked() {
                self.prefs.look.wallpaper = None;
                (apply, save) = (true, true);
            }
        });
        ui.add_space(8.0);
        if let Some(path) = &self.prefs.look.wallpaper {
            let status = match (&self.theme_extra.wallpaper_error, &self.theme_extra.wallpaper_texture) {
                (Some(e), _) => crate::i18n::trf("Couldn't show {file}: {e}", &[("file", path), ("e", e)]),
                (None, Some(_)) => path.clone(),
                (None, None) => crate::i18n::tr("Loading…").to_string(),
            };
            note(ui, t, &status);
            let id = egui::Id::new("customize");
            save |= slider_row(ui, t, id.with("dim"), "Darken", &mut self.prefs.look.dim, 100.0).1;
            // (Blurring takes a moment, so only once the slider is let go.)
            let blurred = slider_row(ui, t, id.with("blur"), "Blur", &mut self.prefs.look.blur, 100.0).1;
            let (moved, done) = slider_row(ui, t, id.with("clear"), "Panel transparency", &mut self.prefs.glass_transparency, 100.0);
            apply |= blurred || moved;
            save |= blurred || done;
        }

        section(ui, t, 3, "Font");
        let added = egui::Id::new("customize_font_added");
        if secondary_button(ui, t, "Add a Font File…").clicked() {
            let dialog = rfd::FileDialog::new().set_title(crate::i18n::tr("Add a Font File")).add_filter(crate::i18n::tr("Fonts"), &crate::system_fonts::EXTS);
            // (Several: a family's regular, bold and italic are files of their own.)
            let mut error = String::new();
            for file in dialog.pick_files().unwrap_or_default() {
                match crate::system_fonts::add(&file) {
                    Ok(font) => {
                        self.prefs.look.font = Some(font);
                        crate::style::look_for_fonts_again();
                        (apply, save) = (true, true);
                    }
                    Err(e) => error = crate::i18n::trf("Couldn't add {file}: {e}", &[("file", &file.display()), ("e", &e)]),
                }
            }
            ui.data_mut(|d| d.insert_temp(added, error));
        }
        let error: String = ui.data(|d| d.get_temp(added)).unwrap_or_default();
        if !error.is_empty() {
            note(ui, t, &error);
        }
        ui.add_space(8.0);
        match crate::system_fonts::families(ui.ctx()) {
            Some(fonts) => {
                let current = self.prefs.look.font.clone();
                let mut pick = None;
                side_row(ui, t, "Text font", "Any font installed on this PC or added here. Code blocks keep theirs.", false, 276.0, |ui| {
                    let default = crate::i18n::tr("Default");
                    crate::ui::select::Select::from_id_salt("customize_font").width(236.0).selected_text(current.as_deref().unwrap_or(default)).show_ui(ui, |ui| {
                        if crate::ui::select::option(ui, current.is_none(), default).clicked() {
                            pick = Some(None);
                        }
                        for font in fonts.iter() {
                            if crate::ui::select::option(ui, current.as_ref() == Some(font), font.as_str()).clicked() {
                                pick = Some(Some(font.clone()));
                            }
                        }
                    });
                });
                if let Some(font) = pick {
                    self.prefs.look.font = font;
                    (apply, save) = (true, true);
                }
            }
            None => note(ui, t, "Looking for the fonts on this PC…"),
        }

        section(ui, t, 4, "Corners");
        let corners = &mut self.prefs.look.corners;
        let label = |v: f32| if v == CORNERS_NORMAL { crate::i18n::tr("Normal").to_string() } else { format!("{v:.0}%") };
        save |= slider_row_fmt(ui, t, egui::Id::new("customize_corners"), "Square to round", corners, 100.0, label).1;
        // The middle is easy to hit again.
        if (*corners - CORNERS_NORMAL).abs() <= 2.0 {
            *corners = CORNERS_NORMAL;
        }

        section(ui, t, 5, "Channel Text Size");
        note(ui, t, "How big channel names are in the channel list. Chat text has its own size under Accessibility.");
        for (title, size, normal) in [
            ("Text channels", &mut self.prefs.look.text_channel_size, 16.0),
            ("Voice channels", &mut self.prefs.look.voice_channel_size, 16.0),
            ("People in voice channels", &mut self.prefs.look.voice_user_size, 14.0),
        ] {
            let at = TEXT_SIZES.iter().position(|s| (s - *size).abs() < 0.5).or_else(|| TEXT_SIZES.iter().position(|s| *s == normal)).unwrap_or(3);
            let desc = crate::i18n::trf("Default: {n}px", &[("n", &normal)]);
            if let Some(i) = marks_slider(ui, t, title, &desc, &["12px", "14px", "15px", "16px", "18px", "20px", "24px"], at) {
                *size = TEXT_SIZES[i];
                save = true;
            }
        }

        section(ui, t, 6, "Saved Looks");
        note(ui, t, "Keeps everything on this page with the theme it's on. Themes from .css files and QuickCSS aren't part of a look.");
        let name_id = egui::Id::new("customize_look_name");
        let mut name: String = ui.data(|d| d.get_temp(name_id)).unwrap_or_default();
        let mut keep = false;
        ui.horizontal(|ui| {
            let r = ui.add(TextEdit::singleline(&mut name).hint_text(crate::i18n::tr("Name this look")).char_limit(40).margin(egui::Margin::symmetric(10.0, 7.0)).desired_width(240.0));
            keep |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            keep |= Button::primary("Save Look").size(Size::Sm).show(ui, t).clicked();
        });
        if keep && !name.trim().is_empty() {
            let base = if self.rencord.theme.base.is_empty() { "dark" } else { &self.rencord.theme.base };
            keep_look(&mut self.prefs, base, name.trim());
            name.clear();
            save = true;
        }
        ui.data_mut(|d| d.insert_temp(name_id, name));
        ui.add_space(12.0);

        let (mut wear, mut drop) = (None, None);
        for (i, saved) in self.prefs.looks.iter().enumerate() {
            Frame::none().fill(t.bg_secondary).rounding(8.0).inner_margin(14.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&saved.name).font(bold_font(16.0)).color(t.header_primary));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if Button::secondary("Delete").size(Size::Sm).show(ui, t).clicked() {
                            drop = Some(i);
                        }
                        if Button::primary("Use").size(Size::Sm).show(ui, t).clicked() {
                            wear = Some(saved.clone());
                        }
                    });
                });
            });
            ui.add_space(8.0);
        }
        if let Some(i) = drop {
            self.prefs.looks.remove(i);
            save = true;
        }

        ui.add_space(16.0);
        if secondary_button(ui, t, "Reset This Page").clicked() {
            self.prefs.look = Look::default();
            (apply, save) = (true, true);
        }

        if save {
            self.save_prefs();
        }
        if let Some(saved) = wear {
            let base = saved.base.clone();
            wear_look(&mut self.prefs, saved);
            self.save_prefs();
            self.set_base_theme(&base);
        } else if apply {
            self.apply_theme();
        }
    }

    /// Customize → Background Gradient: your own colour theme, made like
    /// Discord's custom one. Changing it turns it on.
    fn gradient_editor(&mut self, ui: &mut Ui, t: &Theme, mut apply: bool, mut save: bool) -> (bool, bool) {
        note(ui, t, "Make your own colour theme: pick up to five colours and which way they run. Discord+ tints its panels and text to match, like the premade colour themes under Appearance.");
        let on = self.prefs.theme_color.as_deref() == Some(CUSTOM_GRADIENT);
        let mut changed = false;
        // The gradient as it'll be laid over the window.
        let look = &self.prefs.look;
        let g = crate::style::Gradient::even(&look.gradient_colors(), look.gradient_angle);
        let stops: Vec<(f32, Color32)> = g.stops.iter().map(|&(c, at)| (at, c)).collect();
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width().min(480.0), 96.0), egui::Sense::hover());
        super::gradient::rounded_rect(ui.painter(), rect, 8.0, look.gradient_angle, &stops);
        ui.add_space(12.0);

        let count = self.prefs.look.gradient.len();
        let mut remove = None;
        for (i, rgb) in self.prefs.look.gradient.iter_mut().enumerate() {
            let title = crate::i18n::trf("Colour {n}", &[("n", &(i + 1))]);
            side_row(ui, t, &title, "", false, 200.0, |ui| {
                ui.spacing_mut().interact_size = egui::vec2(56.0, 32.0);
                changed |= egui::color_picker::color_edit_button_srgb(ui, rgb).changed();
                if count > 2 && Button::secondary("Remove").size(Size::Sm).show(ui, t).clicked() {
                    remove = Some(i);
                }
            });
            ui.add_space(4.0);
        }
        if let Some(i) = remove {
            self.prefs.look.gradient.remove(i);
            changed = true;
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if count < GRADIENT_MAX && secondary_button(ui, t, "Add a Colour").clicked() {
                // The last colour again, to change from there.
                let last = self.prefs.look.gradient.last().copied().unwrap_or([0x58, 0x65, 0xf2]);
                self.prefs.look.gradient.push(last);
                changed = true;
            }
            if on {
                if secondary_button(ui, t, "Turn Off").clicked() {
                    self.prefs.theme_color = Some("none".into());
                    (apply, save) = (true, true);
                }
            } else if Button::primary("Use This Gradient").size(Size::Sm).show(ui, t).clicked() {
                changed = true;
            }
        });
        ui.add_space(8.0);
        let id = egui::Id::new("customize_gradient");
        let (moved, done) = slider_row_fmt(ui, t, id.with("angle"), "Direction", &mut self.prefs.look.gradient_angle, 360.0, |v| format!("{v:.0}°"));
        let (moved2, done2) = slider_row(ui, t, id.with("strength"), "Gradient strength", &mut self.prefs.look.gradient_strength, 100.0);
        if changed || moved || moved2 {
            self.prefs.theme_color = Some(CUSTOM_GRADIENT.into());
            apply = true;
        }
        save |= changed || done || done2;
        if !on {
            note(ui, t, "Off. Changing it, or Use This Gradient, puts it on in place of the colour theme you have now.");
        } else if self.prefs.look.wallpaper.is_some() {
            note(ui, t, "Your wallpaper shows behind the panels; the gradient tints them.");
        }
        (apply, save)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_go_from_square_to_pill() {
        // A 32 px button with 8 px corners.
        assert_eq!(rounded(8.0, 32.0, true, 0.0), 0.0);
        assert_eq!(rounded(8.0, 32.0, true, CORNERS_NORMAL), 8.0);
        assert_eq!(rounded(8.0, 32.0, true, 100.0), 16.0);
        // A card gets rounder, not a pill.
        assert_eq!(rounded(8.0, 300.0, false, 100.0), 16.0);
        // Joined edges and circles stay.
        assert_eq!(rounded(0.0, 32.0, true, 100.0), 0.0);
        assert_eq!(rounded(16.0, 32.0, true, 0.0), 16.0);
    }

    #[test]
    fn light_accents_are_warned_about() {
        assert!(white_readable_on(Color32::from_rgb(0x58, 0x65, 0xf2)));
        assert!(!white_readable_on(Color32::from_rgb(0xff, 0xe0, 0x00)));
    }

    #[test]
    fn white_turns_dark_only_on_a_light_box() {
        let all = egui::Rect::EVERYTHING;
        let at = |x: f32| egui::Rect::from_min_size(egui::pos2(x, 0.0), egui::vec2(50.0, 20.0));
        let knob = |x: f32| egui::Shape::circle_filled(egui::pos2(x + 25.0, 10.0), 4.0, Color32::WHITE);
        let mut boxes = Vec::new();
        let mut fill = |mut s: egui::Shape| {
            ink_shape(&mut s, all, &mut boxes);
            if let egui::Shape::Circle(c) = s { c.fill } else { Color32::PLACEHOLDER }
        };
        fill(egui::Shape::rect_filled(at(0.0), 4.0, Color32::WHITE));
        assert_ne!(fill(knob(0.0)), Color32::WHITE);
        assert_eq!(fill(knob(100.0)), Color32::WHITE, "beside it");
        // A dark box over the light one: white again.
        fill(egui::Shape::rect_filled(at(0.0), 4.0, Color32::BLACK));
        assert_eq!(fill(knob(0.0)), Color32::WHITE);
        // A knob on a 4 px slider bar stays white; a switch's, inside its pill, doesn't.
        for (height, dark) in [(4.0, false), (24.0, true)] {
            let mut boxes = Vec::new();
            let bar = egui::Rect::from_center_size(egui::pos2(50.0, 50.0), egui::vec2(60.0, height));
            let mut knob = egui::Shape::circle_filled(bar.center(), 8.0, Color32::WHITE);
            ink_shape(&mut egui::Shape::rect_filled(bar, 2.0, Color32::WHITE), egui::Rect::EVERYTHING, &mut boxes);
            ink_shape(&mut knob, egui::Rect::EVERYTHING, &mut boxes);
            let egui::Shape::Circle(c) = knob else { unreachable!() };
            assert_eq!(c.fill != Color32::WHITE, dark);
        }
    }

    #[test]
    fn older_preferences_read_as_the_plain_look() {
        let prefs: LocalPrefs = serde_json::from_str(r#"{"zoom":1.5}"#).unwrap();
        assert_eq!((prefs.zoom, prefs.look), (1.5, Look::default()));
        assert!(prefs.looks.is_empty());
        // A look saved before the gradient and channel sizes gets their defaults.
        let prefs: LocalPrefs = serde_json::from_str(r#"{"look":{"accent":[1,2,3],"corners":10}}"#).unwrap();
        assert_eq!((prefs.look.text_channel_size, prefs.look.voice_user_size, prefs.look.gradient.len()), (16.0, 14.0, 2));
        assert_eq!(prefs.look.accent, Some([1, 2, 3]));
    }

    #[test]
    fn a_saved_look_comes_back_after_changes() {
        let mut prefs = LocalPrefs { theme_follow_device: true, glass_transparency: 70.0, ..Default::default() };
        prefs.look = Look { accent: Some([1, 2, 3]), font: Some("Georgia".into()), corners: 0.0, ..Default::default() };
        let mine = prefs.look.clone();
        keep_look(&mut prefs, "onyx", "Mine");
        (prefs.look, prefs.glass_transparency) = (Look::default(), 10.0);
        // It survives being written down and read again.
        let mut prefs: LocalPrefs = serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
        let saved = prefs.looks[0].clone();
        wear_look(&mut prefs, saved);
        assert_eq!((&prefs.look, prefs.glass_transparency, prefs.theme_dark.as_str(), prefs.theme_follow_device), (&mine, 70.0, "onyx", false));
        // The same name again replaces it.
        keep_look(&mut prefs, "dark", "Mine");
        assert_eq!((prefs.looks.len(), prefs.looks[0].base.as_str()), (1, "dark"));
    }

    #[test]
    fn a_windows_path_survives_the_wallpaper_key() {
        let look = Look { wallpaper: Some(r"C:\Pictures\a:b.png".into()), blur: 40.0, ..Default::default() };
        let key = look.wallpaper_key().unwrap();
        assert_eq!(key.strip_prefix(LOCAL).and_then(|k| k.split_once(':')), Some(("40", r"C:\Pictures\a:b.png")));
    }
}
