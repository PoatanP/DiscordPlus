//! The media editor (Discord+'s own): caption, draw on, blur, crop, turn and
//! trim a GIF, video, photo or screenshot, then add it to your message. It
//! opens from a picture's right-click menu ("Edit Image"), an upload's Edit
//! button (pasted screenshots too) and the GIF picker's "Make a GIF". The
//! pictures themselves: `media_edit.rs`.

use crate::app::RustCord;
use crate::media_edit::{self, Edits, Exported, Mark, Media, Tool};
use crate::style::{bold_font, overlay, Theme};
use discord::model::Id;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Pos2, Rect, ScrollArea, Sense, Stroke, TextEdit, Ui};
use std::collections::HashMap;
use std::sync::{mpsc, Arc};
use std::time::Instant;

/// What dragging on the picture does.
#[derive(Clone, Copy, PartialEq)]
enum Pick {
    Draw(Tool),
    Crop,
}

const PICKS: [(Pick, &str); 7] = [
    (Pick::Draw(Tool::Pen), "Pen"),
    (Pick::Draw(Tool::Highlighter), "Highlighter"),
    (Pick::Draw(Tool::Arrow), "Arrow"),
    (Pick::Draw(Tool::Box), "Box"),
    (Pick::Draw(Tool::Blur), "Blur"),
    (Pick::Draw(Tool::BlackOut), "Black Out"),
    (Pick::Crop, "Crop"),
];

const COLORS: [[u8; 4]; 7] = [
    [255, 255, 255, 255],
    [0, 0, 0, 255],
    [237, 66, 69, 255],
    [254, 231, 92, 255],
    [87, 242, 135, 255],
    [88, 101, 242, 255],
    [235, 69, 158, 255],
];

/// Line widths: thin, medium, thick (shares of the picture's shorter side).
const WIDTHS: [(f32, &str); 3] = [(0.006, "Thin"), (0.012, "Medium"), (0.024, "Thick")];

const SIDE_W: f32 = 270.0;

pub struct MediaEditor {
    channel: Id,
    title: &'static str,
    /// The upload it replaces (its URI), when opened from the upload tray.
    replaces: Option<String>,
    /// The file's name without its extension.
    stem: String,
    loading: Option<mpsc::Receiver<Result<Media, String>>>,
    media: Option<Arc<Media>>,
    /// A smaller copy the preview draws from, for a big picture.
    preview: Option<Arc<Media>>,
    error: Option<String>,
    edits: Edits,
    pick: Pick,
    color: [u8; 4],
    width: f32,
    /// The line or box being drawn, as fractions of the shown picture.
    drawing: Vec<Pos2>,
    /// The preview's frames for `shown`'s edits, and the caption bar's height.
    textures: HashMap<usize, (egui::TextureHandle, u32)>,
    shown: Option<Edits>,
    opened: Instant,
    saving: Option<mpsc::Receiver<Result<Exported, String>>>,
}

/// A file name's stem, from a path or an address ("cat.gif?ex=…" → "cat").
fn stem_of(name: &str) -> String {
    let file = name.split(['?', '#']).next().unwrap_or(name).rsplit(['/', '\\']).next().unwrap_or(name);
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s).trim_start_matches("SPOILER_");
    if stem.is_empty() { "image".into() } else { stem.to_string() }
}

/// Pointer position as a fraction of `rect`.
fn frac(rect: Rect, p: Pos2) -> Pos2 {
    pos2(((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0), ((p.y - rect.top()) / rect.height()).clamp(0.0, 1.0))
}

impl MediaEditor {
    /// A point on the shown picture (fractions, caption bar included) as a
    /// fraction of the turned picture before cropping, or None on the bar.
    fn to_turned(&self, p: Pos2, bar_share: f32) -> Option<[f32; 2]> {
        if p.y < bar_share {
            return None;
        }
        let y = (p.y - bar_share) / (1.0 - bar_share).max(0.01);
        let [l, t, r, b] = self.edits.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]);
        Some([l + p.x * (r - l), t + y.clamp(0.0, 1.0) * (b - t)])
    }

    /// A turned-picture fraction back on the original picture (marks are
    /// kept there, so they turn with it).
    fn to_source(&self, mut p: [f32; 2]) -> [f32; 2] {
        // One clockwise turn takes (x, y) to (1 - y, x).
        for _ in 0..self.edits.turns % 4 {
            p = [p[1], 1.0 - p[0]];
        }
        p
    }
}

impl RustCord {
    /// Open the editor on a file: its frames decode in the background.
    pub fn open_media_editor(&mut self, channel: Id, name: &str, bytes: Arc<[u8]>, replaces: Option<String>, title: &'static str) {
        let (tx, rx) = mpsc::channel();
        let ctx = self.ctx.clone();
        let spawned = std::thread::Builder::new().name("discordplus-media-open".into()).spawn(move || {
            let _ = tx.send(media_edit::decode(&bytes));
            ctx.request_repaint();
        });
        if spawned.is_err() {
            self.toast(crate::i18n::tr("Couldn't open the editor."), true);
            return;
        }
        self.media_editor = Some(MediaEditor {
            channel,
            title,
            replaces,
            stem: stem_of(name),
            loading: Some(rx),
            media: None,
            preview: None,
            error: None,
            edits: Edits::new(1),
            pick: Pick::Draw(Tool::Pen),
            color: COLORS[2],
            width: WIDTHS[1].0,
            drawing: Vec::new(),
            textures: HashMap::new(),
            shown: None,
            opened: Instant::now(),
            saving: None,
        });
    }

    /// Dev aid (`RUSTCORD_DEV_VIEW=media-editor:<file>`): the editor on that
    /// file, captioned.
    pub fn dev_media_editor(&mut self, path: &str) {
        let ch = self.current_channel.or_else(|| self.store.dm_list().first().copied()).or_else(|| self.store.channels.keys().next().copied());
        let (Some(ch), Ok(bytes)) = (ch, std::fs::read(path)) else { return };
        self.open_media_editor(ch, path, bytes.into(), None, "Make a GIF");
        if let Some(ed) = &mut self.media_editor {
            (ed.edits.top, ed.edits.bottom) = ("When the build".into(), "finally passes".into());
        }
    }

    /// The GIF picker's "Make a GIF": a video, GIF or picture from a file.
    pub fn make_gif(&mut self, channel: Id) {
        let kinds = ["mp4", "mov", "m4v", "gif", "webp", "png", "jpg", "jpeg"];
        let dialog = rfd::FileDialog::new().set_title(crate::i18n::tr("Make a GIF")).add_filter(crate::i18n::tr("Videos, GIFs and Pictures"), &kinds);
        let Some(path) = dialog.pick_file() else { return };
        // (Read whole: a 10 s clip is a few MB; this keeps a mistaken pick of a film out.)
        const MAX_FILE: u64 = 200 << 20;
        let read = std::fs::metadata(&path).map_err(|e| e.to_string()).and_then(|m| {
            if m.len() > MAX_FILE { Err(crate::i18n::tr("it's over 200 MB").to_string()) } else { std::fs::read(&path).map_err(|e| e.to_string()) }
        });
        match read {
            Ok(bytes) => self.open_media_editor(channel, &path.to_string_lossy(), bytes.into(), None, "Make a GIF"),
            Err(e) => self.toast(crate::i18n::trf("Couldn't open that file: {e}", &[("e", &e)]), true),
        }
    }

    pub fn media_editor_ui(&mut self, ctx: &egui::Context) {
        // "Edit Image" on a picture in chat, once its file is here.
        if let Some((uri, bytes)) = crate::media_copy::take_edit() {
            if let Some(ch) = self.current_channel {
                self.open_media_editor(ch, &uri, bytes.into(), None, "Edit Image");
            }
        }
        let Some(mut ed) = self.media_editor.take() else { return };
        if let Some(rx) = &ed.loading {
            match rx.try_recv() {
                Ok(Ok(media)) => {
                    ed.edits.trim = (0, media.frames.len());
                    ed.preview = media.preview_copy().map(Arc::new);
                    ed.media = Some(Arc::new(media));
                    ed.loading = None;
                    ed.opened = Instant::now();
                }
                Ok(Err(e)) => {
                    ed.error = Some(crate::i18n::trf("Couldn't open it: {e}", &[("e", &e)]));
                    ed.loading = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    ed.error = Some(crate::i18n::tr("Couldn't open it.").into());
                    ed.loading = None;
                }
            }
        }
        let mut done: Option<Exported> = None;
        if let Some(rx) = &ed.saving {
            match rx.try_recv() {
                Ok(Ok(out)) => done = Some(out),
                Ok(Err(e)) => {
                    ed.error = Some(crate::i18n::trf("Couldn't save it: {e}", &[("e", &e)]));
                    ed.saving = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    ed.error = Some(crate::i18n::tr("Couldn't save it.").into());
                    ed.saving = None;
                }
            }
        }
        if let Some(out) = done {
            self.finish_media_edit(ed, out);
            return;
        }

        let t = self.theme.clone();
        let screen = ctx.screen_rect();
        let width = (screen.width() - 80.0).clamp(560.0, 1180.0);
        let height = (screen.height() - 80.0).clamp(420.0, 780.0);
        let (mut close, mut save) = (false, false);
        super::guild_pages::modal_frame(ctx, &t, "media_editor", width, |ui| {
            ui.set_height(height);
            let full = ui.max_rect();
            let head = Rect::from_min_size(full.min, vec2(full.width(), 56.0));
            ui.painter().text(pos2(head.left() + 20.0, head.center().y), Align2::LEFT_CENTER, crate::i18n::tr(ed.title), bold_font(20.0), t.header_primary);
            if super::guild_pages::close_button(ui, &t, pos2(head.right() - 26.0, head.center().y), "media_editor") {
                close = true;
            }
            let foot = Rect::from_min_max(pos2(full.left(), full.bottom() - 64.0), full.max);
            let body = Rect::from_min_max(pos2(full.left() + 16.0, head.bottom()), pos2(full.right() - 16.0, foot.top()));
            if ed.media.is_some() {
                let tools = Rect::from_min_size(body.min, vec2(body.width() - SIDE_W - 16.0, 40.0));
                tool_bar(ui, &t, tools, &mut ed);
                let canvas = Rect::from_min_max(pos2(body.left(), tools.bottom() + 8.0), pos2(tools.right(), body.bottom()));
                picture(ui, &t, canvas, &mut ed);
                let side = Rect::from_min_max(pos2(body.right() - SIDE_W, body.top()), body.max);
                let mut sui = ui.new_child(egui::UiBuilder::new().max_rect(side));
                ScrollArea::vertical().id_salt("media_editor_side").auto_shrink([false, false]).show(&mut sui, |ui| side_panel(ui, &t, &mut ed));
            } else {
                ui.painter().rect_filled(body, 8.0, t.bg_tertiary);
                match &ed.error {
                    Some(e) => {
                        ui.painter().text(body.center(), Align2::CENTER_CENTER, e, FontId::proportional(15.0), t.text_muted);
                    }
                    None => {
                        ui.put(Rect::from_center_size(body.center(), vec2(32.0, 32.0)), egui::Spinner::new().size(32.0));
                    }
                }
            }
            // Footer: what comes out, any problem, Cancel and Add.
            let mut fui = ui.new_child(egui::UiBuilder::new().max_rect(foot.shrink2(vec2(20.0, 12.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
            let ready = ed.media.is_some() && ed.saving.is_none();
            let label = if ed.replaces.is_some() { "Save" } else { "Add to Message" };
            if super::button::Button::primary(if ed.saving.is_some() { "Saving…" } else { label }).enabled(ready).show(&mut fui, &t).clicked() {
                save = true;
            }
            fui.add_space(8.0);
            if super::button::Button::secondary("Cancel").show(&mut fui, &t).clicked() {
                close = true;
            }
            fui.add_space(16.0);
            let line = match (&ed.error, &ed.media) {
                (Some(e), Some(_)) => Some((e.clone(), t.danger)),
                (None, Some(m)) => Some((output_summary(&ed, m), t.text_muted)),
                _ => None,
            };
            if let Some((text, color)) = line {
                fui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(text).size(13.0).color(color)).truncate());
                });
            }
        });
        // Ctrl + Z: the last mark goes (not while typing, where it undoes the text).
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Z)) && ctx.memory(|m| m.focused().is_none()) {
            ed.edits.marks.pop();
        }
        if save {
            if let Some(media) = ed.media.clone() {
                let (tx, rx) = mpsc::channel();
                let (edits, ctx) = (ed.edits.clone(), ctx.clone());
                let spawned = std::thread::Builder::new().name("discordplus-media-save".into()).spawn(move || {
                    let out = match ttf_parser::Face::parse(media_edit::font(), 0) {
                        Ok(face) => crate::net_images::survive_panic("media editor", || media_edit::export(&media, &edits, &face, media_edit::MAX_BYTES)),
                        Err(e) => Err(e.to_string()),
                    };
                    let _ = tx.send(out);
                    ctx.request_repaint();
                });
                if spawned.is_ok() {
                    ed.saving = Some(rx);
                    ed.error = None;
                }
            }
        }
        if !close {
            self.media_editor = Some(ed);
        }
    }

    /// The edited file goes to the message's uploads (in place of the one it
    /// came from, when there was one).
    fn finish_media_edit(&mut self, ed: MediaEditor, out: Exported) {
        let name = format!("{}.{}", ed.stem, out.ext);
        let ch = ed.channel;
        let at = ed.replaces.as_ref().and_then(|uri| self.uploads.get(&ch)?.iter().position(|u| &u.uri == uri));
        if let Some(i) = at {
            self.remove_upload(ch, i);
        }
        let before = self.uploads.get(&ch).map_or(0, Vec::len);
        self.add_upload_bytes(ch, name, out.bytes);
        if let (Some(i), Some(list)) = (at, self.uploads.get_mut(&ch)) {
            if list.len() > before {
                let added = list.remove(list.len() - 1);
                list.insert(i.min(list.len()), added);
            }
        }
        if let Some(note) = out.note {
            self.toast(note, false);
        }
    }
}

/// "480 × 270 px · 34 frames · 2.6 s": what Save makes (before any shrinking).
fn output_summary(ed: &MediaEditor, media: &Media) -> String {
    let Some(first) = media.frames.first() else { return String::new() };
    let (mut w, mut h) = first.dimensions();
    if ed.edits.turns % 2 == 1 {
        (w, h) = (h, w);
    }
    if let Some([l, t, r, b]) = ed.edits.crop {
        (w, h) = (((r - l) * w as f32) as u32, ((b - t) * h as f32) as u32);
    }
    let k = ed.edits.scale;
    let size = format!("{} × {} px", (w as f32 * k).round().max(1.0), (h as f32 * k).round().max(1.0));
    let timeline = media_edit::timeline(&media.delays, &ed.edits);
    if timeline.len() < 2 {
        return size;
    }
    let ms: u32 = timeline.iter().map(|f| f.1).sum();
    crate::i18n::trf("{size} · {n} frames · {s} s", &[("size", &size), ("n", &timeline.len()), ("s", &format_args!("{:.1}", ms as f32 / 1000.0))])
}

/// Pill buttons for the drawing tools and crop, the colours, the line
/// widths, Undo, Rotate and (cropped) Uncrop.
fn tool_bar(ui: &mut Ui, t: &Theme, rect: Rect, ed: &mut MediaEditor) {
    let mut x = rect.left();
    let pill = |ui: &mut Ui, x: &mut f32, label: &str, on: bool, id: &str| -> bool {
        let text = crate::i18n::tr(label);
        let w = ui.fonts(|f| f.layout_no_wrap(text.to_string(), bold_font(13.0), Color32::WHITE).size().x) + 20.0;
        let r = Rect::from_min_size(pos2(*x, rect.top() + 4.0), vec2(w, 30.0));
        *x += w + 4.0;
        let resp = ui.interact(r, egui::Id::new(("media_tool", id)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let fill = if on { t.accent } else if resp.hovered() { overlay(0.2) } else { overlay(0.1) };
        ui.painter().rect_filled(r, 15.0, fill);
        ui.painter().text(r.center(), Align2::CENTER_CENTER, text, bold_font(13.0), if on { Color32::WHITE } else { t.text_normal });
        super::a11y(&resp, egui::WidgetType::Button, text);
        resp.clicked()
    };
    for (pick, label) in PICKS {
        if pill(ui, &mut x, label, ed.pick == pick, label) {
            ed.pick = pick;
        }
    }
    x += 8.0;
    for c in COLORS {
        let r = Rect::from_center_size(pos2(x + 11.0, rect.top() + 19.0), vec2(22.0, 22.0));
        x += 26.0;
        let resp = ui.interact(r, egui::Id::new(("media_color", c)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let picked = ed.color == c;
        ui.painter().circle(r.center(), 9.0, Color32::from_rgb(c[0], c[1], c[2]), Stroke::new(if picked { 2.5_f32 } else { 1.0 }, if picked { t.header_primary } else { overlay(0.3) }));
        if resp.clicked() {
            ed.color = c;
        }
    }
    x += 8.0;
    for (w, label) in WIDTHS {
        let r = Rect::from_center_size(pos2(x + 13.0, rect.top() + 19.0), vec2(26.0, 26.0));
        x += 28.0;
        let resp = ui.interact(r, egui::Id::new(("media_width", label)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(crate::i18n::tr(label));
        if ed.width == w || resp.hovered() {
            ui.painter().rect_filled(r, 6.0, overlay(if ed.width == w { 0.2 } else { 0.1 }));
        }
        ui.painter().circle_filled(r.center(), 2.0 + w * 300.0, t.text_normal);
        if resp.clicked() {
            ed.width = w;
        }
    }
    x += 8.0;
    if !ed.edits.marks.is_empty() && pill(ui, &mut x, "Undo", false, "undo") {
        ed.edits.marks.pop();
    }
    if pill(ui, &mut x, "Rotate", false, "rotate") {
        ed.edits.turns = (ed.edits.turns + 1) % 4;
        ed.edits.crop = None;
    }
    if ed.edits.crop.is_some() && pill(ui, &mut x, "Uncrop", false, "uncrop") {
        ed.edits.crop = None;
    }
}

/// The picture as it will be sent, playing, and drawing on it.
fn picture(ui: &mut Ui, t: &Theme, canvas: Rect, ed: &mut MediaEditor) {
    ui.painter().rect_filled(canvas, 8.0, t.bg_tertiary);
    let Some(media) = ed.preview.clone().or_else(|| ed.media.clone()) else { return };
    if ed.shown.as_ref() != Some(&ed.edits) {
        ed.textures.clear();
        ed.shown = Some(ed.edits.clone());
    }
    // The frame showing now, by the edited timeline.
    let timeline = media_edit::timeline(&media.delays, &ed.edits);
    let total: u32 = timeline.iter().map(|f| f.1).sum::<u32>().max(1);
    let mut at = (ed.opened.elapsed().as_millis() % u128::from(total)) as u32;
    let mut index = timeline.first().map_or(0, |f| f.0);
    for (i, ms) in &timeline {
        if at < *ms {
            index = *i;
            if timeline.len() > 1 {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(u64::from(ms - at)));
            }
            break;
        }
        at -= ms;
    }
    if !ed.textures.contains_key(&index) {
        let Ok(face) = ttf_parser::Face::parse(media_edit::font(), 0) else { return };
        let (img, bar) = media_edit::render(&media.frames[index], &ed.edits, &face);
        let pixels = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
        let tex = ui.ctx().load_texture(format!("media_editor_{index}"), pixels, egui::TextureOptions::LINEAR);
        ed.textures.insert(index, (tex, bar));
    }
    let Some((tex, bar)) = ed.textures.get(&index) else { return };
    let size = tex.size_vec2();
    let fit = ((canvas.width() - 16.0) / size.x).min((canvas.height() - 16.0) / size.y);
    let shown = Rect::from_center_size(canvas.center(), size * fit);
    ui.painter().image(tex.id(), shown, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    let bar_share = *bar as f32 / size.y.max(1.0);

    // Drawing: what's being drawn shows as you drag, and becomes a mark (or
    // the crop) when you let go.
    let resp = ui.interact(shown, egui::Id::new("media_editor_canvas"), Sense::drag()).on_hover_cursor(egui::CursorIcon::Crosshair);
    if let Some(p) = resp.interact_pointer_pos() {
        let f = frac(shown, p);
        if resp.drag_started() {
            ed.drawing = vec![f];
        } else if resp.dragged() {
            match ed.pick {
                Pick::Draw(Tool::Pen | Tool::Highlighter) => ed.drawing.push(f),
                _ => {
                    ed.drawing.truncate(1);
                    ed.drawing.push(f);
                }
            }
        }
    }
    if resp.drag_stopped() && !ed.drawing.is_empty() {
        let points = std::mem::take(&mut ed.drawing);
        let turned: Vec<[f32; 2]> = points.iter().filter_map(|p| ed.to_turned(*p, bar_share)).collect();
        match ed.pick {
            Pick::Crop => {
                if let (Some(a), Some(b)) = (turned.first(), turned.last()) {
                    let c = [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])];
                    if c[2] - c[0] > 0.02 && c[3] - c[1] > 0.02 {
                        ed.edits.crop = Some(c);
                    }
                }
            }
            Pick::Draw(tool) if !turned.is_empty() => {
                let points = turned.into_iter().map(|p| ed.to_source(p)).collect();
                ed.edits.marks.push(Mark { tool, points, color: ed.color, width: ed.width });
            }
            Pick::Draw(_) => {}
        }
    }
    if let (Some(a), Some(b)) = (ed.drawing.first(), ed.drawing.last()) {
        let at = |f: &Pos2| shown.min + vec2(f.x * shown.width(), f.y * shown.height());
        let ink = Color32::from_rgba_unmultiplied(ed.color[0], ed.color[1], ed.color[2], 220);
        let line = Stroke::new((ed.width * shown.width().min(shown.height())).max(2.0), ink);
        let area = Rect::from_two_pos(at(a), at(b));
        let p = ui.painter_at(shown);
        match ed.pick {
            Pick::Draw(Tool::Pen | Tool::Highlighter) => {
                p.add(egui::Shape::line(ed.drawing.iter().map(at).collect(), line));
            }
            Pick::Draw(Tool::Arrow) => p.arrow(at(a), at(b) - at(a), line),
            Pick::Draw(Tool::Box) => {
                p.rect_stroke(area, 0.0, line);
            }
            Pick::Draw(Tool::Blur | Tool::BlackOut) => {
                p.rect(area, 0.0, Color32::from_black_alpha(140), Stroke::new(1.0_f32, Color32::WHITE));
            }
            Pick::Crop => {
                // Outside the crop dims.
                for r in [Rect::from_min_max(shown.min, pos2(shown.right(), area.top())), Rect::from_min_max(pos2(shown.left(), area.bottom()), shown.max), Rect::from_min_max(pos2(shown.left(), area.top()), pos2(area.left(), area.bottom())), Rect::from_min_max(pos2(area.right(), area.top()), pos2(shown.right(), area.bottom()))] {
                    p.rect_filled(r, 0.0, Color32::from_black_alpha(150));
                }
                p.rect_stroke(area, 0.0, Stroke::new(1.5_f32, Color32::WHITE));
            }
        }
    }
}

/// Captions, the animation's trim and speed, and the size.
fn side_panel(ui: &mut Ui, t: &Theme, ed: &mut MediaEditor) {
    ui.spacing_mut().item_spacing.y = 6.0;
    let heading = |ui: &mut Ui, text: &str| {
        ui.add_space(8.0);
        ui.label(egui::RichText::new(crate::i18n::tr(text)).font(bold_font(12.0)).color(t.text_muted));
    };
    let field = |ui: &mut Ui, value: &mut String, hint: &str, id: &str| {
        egui::Frame::none().fill(t.input_bg).rounding(6.0).inner_margin(8.0).show(ui, |ui| {
            ui.add(TextEdit::multiline(value).id(egui::Id::new(("media_text", id))).hint_text(crate::i18n::tr(hint)).desired_rows(1).desired_width(f32::INFINITY).frame(false).text_color(t.text_normal).char_limit(300));
        });
    };
    let e = &mut ed.edits;
    heading(ui, "CAPTIONS");
    field(ui, &mut e.top, "Top text", "top");
    field(ui, &mut e.bottom, "Bottom text", "bottom");
    field(ui, &mut e.bar, "Caption above the picture", "bar");
    ui.add(egui::Slider::new(&mut e.text_size, 0.4..=2.5).text(crate::i18n::tr("Text size")).show_value(false));
    ui.horizontal(|ui| {
        for c in [[255, 255, 255, 255], [0, 0, 0, 255], [254, 231, 92, 255], [237, 66, 69, 255]] {
            let (r, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
            let picked = e.text_color == c;
            ui.painter().circle(r.center(), 9.0, Color32::from_rgb(c[0], c[1], c[2]), Stroke::new(if picked { 2.5_f32 } else { 1.0 }, if picked { t.header_primary } else { overlay(0.3) }));
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                e.text_color = c;
            }
        }
        ui.add_space(8.0);
        super::compose_tools::checkbox(ui, t, &mut e.outline, "Outline");
    });
    if let Some(media) = ed.media.as_ref().filter(|m| m.animated()) {
        let last = media.frames.len();
        heading(ui, "ANIMATION");
        let (mut start, mut end) = e.trim;
        ui.add(egui::Slider::new(&mut start, 0..=last - 1).text(crate::i18n::tr("First frame")));
        ui.add(egui::Slider::new(&mut end, 1..=last).text(crate::i18n::tr("Last frame")));
        e.trim = (start.min(end.saturating_sub(1)), end.max(start + 1));
        ui.add(egui::Slider::new(&mut e.speed, 0.25..=4.0).logarithmic(true).text(crate::i18n::tr("Speed")).custom_formatter(|v, _| format!("{v:.2}×")));
        super::compose_tools::checkbox(ui, t, &mut e.reverse, "Reverse");
        super::compose_tools::checkbox(ui, t, &mut e.boomerang, "Boomerang (forwards, then back)");
    }
    heading(ui, "SIZE");
    let mut percent = (e.scale * 100.0).round();
    ui.add(egui::Slider::new(&mut percent, 10.0..=100.0).suffix(" %").text(crate::i18n::tr("Size")));
    e.scale = percent / 100.0;
    ui.add_space(8.0);
    ui.label(egui::RichText::new(crate::i18n::tr("Drag on the picture to draw, blur or crop. Over 10 MB, it's made smaller when you save.")).size(12.0).color(t.text_muted));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_lose_their_path_query_and_extension() {
        assert_eq!(stem_of("https://cdn.discordapp.com/attachments/1/2/cat.gif?ex=1&is=2"), "cat");
        assert_eq!(stem_of("C:\\Users\\me\\Videos\\clip.final.mp4"), "clip.final");
        assert_eq!(stem_of("bytes://upload/3/SPOILER_image.png"), "image");
        assert_eq!(stem_of(""), "image");
    }

    #[test]
    fn a_point_drawn_on_a_turned_cropped_picture_lands_on_the_original() {
        let mut ed = Edits::new(1);
        ed.turns = 1;
        ed.crop = Some([0.5, 0.0, 1.0, 1.0]);
        let editor = MediaEditor {
            channel: Id(1),
            title: "Edit Image",
            replaces: None,
            stem: String::new(),
            loading: None,
            media: None,
            preview: None,
            error: None,
            edits: ed,
            pick: Pick::Crop,
            color: COLORS[0],
            width: WIDTHS[0].0,
            drawing: Vec::new(),
            textures: HashMap::new(),
            shown: None,
            opened: Instant::now(),
            saving: None,
        };
        // The shown picture's top-left is the turned picture's (0.5, 0), which is the
        // original's (0, 0.5): turned clockwise, its left edge became the top.
        let turned = editor.to_turned(pos2(0.0, 0.0), 0.0).unwrap();
        assert_eq!(turned, [0.5, 0.0]);
        assert_eq!(editor.to_source(turned), [0.0, 0.5]);
        // On the caption bar: nothing.
        assert!(editor.to_turned(pos2(0.5, 0.1), 0.2).is_none());
    }
}
