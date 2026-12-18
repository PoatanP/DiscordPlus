//! The media editor's pictures (the window is `ui/media_editor.rs`): a GIF,
//! video, photo or screenshot as frames, your edits drawn into them
//! (captions, drawing, blur and black-out, crop, turning, trim, speed…), and
//! the result encoded small enough to send (10 MB, Discord's limit without
//! Nitro).
//!
//! Every position and size in [`Edits`] is a fraction of the picture, so the
//! same edits draw the same on the preview's small copy and on the full file.

use image::{imageops, Rgba, RgbaImage};
use std::collections::HashMap;
use tiny_skia as sk;

/// Discord's upload limit without Nitro.
pub const MAX_BYTES: usize = 10 * 1024 * 1024;
/// An animation keeps at most this many frames, at most this big: a GIF's
/// file grows with both, and each frame stays in memory while you edit.
const MAX_FRAMES: usize = 150;
const MAX_ANIM_SIDE: u32 = 480;
/// A still's longest side (a 4K screenshot stays sharp).
const MAX_STILL_SIDE: u32 = 4096;
/// A video becomes about 15 frames a second (and at most [`MAX_FRAMES`]: 10 s).
const VIDEO_FRAME_MS: u32 = 66;
/// The preview's copy of a big still: its longest side.
const PREVIEW_SIDE: u32 = 1280;

pub struct Media {
    pub frames: Vec<RgbaImage>,
    /// How long each frame shows, in ms.
    pub delays: Vec<u32>,
    /// A photo (JPEG): saved as one again.
    pub photo: bool,
}

impl Media {
    pub fn animated(&self) -> bool {
        self.frames.len() > 1
    }

    /// A smaller copy for the preview, when the picture is big (None: it isn't).
    pub fn preview_copy(&self) -> Option<Media> {
        let (w, h) = self.frames.first()?.dimensions();
        (w.max(h) > PREVIEW_SIDE).then(|| Media { frames: self.frames.iter().map(|f| fit(f.clone(), PREVIEW_SIDE)).collect(), delays: self.delays.clone(), photo: self.photo })
    }
}

/// A file as frames: GIF, animated WebP or PNG, a still picture, or (Windows
/// and Linux) an MP4 video. Files from other people are decoded with the
/// limits pictures in chat have.
pub fn decode(bytes: &[u8]) -> Result<Media, String> {
    crate::net_images::survive_panic("media editor", || decode_inner(bytes))
}

fn decode_inner(bytes: &[u8]) -> Result<Media, String> {
    use image::codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder};
    use image::{AnimationDecoder, ImageFormat};
    let cursor = || std::io::Cursor::new(bytes);
    let err = |e: image::ImageError| e.to_string();
    let format = match image::guess_format(bytes) {
        Ok(format) => format,
        Err(_) => return video(bytes),
    };
    let frames = match format {
        ImageFormat::Gif => Some(crate::video::limited(GifDecoder::new(cursor()).map_err(err)?)?.into_frames()),
        ImageFormat::WebP => {
            let d = WebPDecoder::new(cursor()).map_err(err)?;
            if d.has_animation() { Some(crate::video::limited(d)?.into_frames()) } else { None }
        }
        ImageFormat::Png => {
            let d = PngDecoder::new(cursor()).map_err(err)?;
            if d.is_apng().map_err(err)? { Some(crate::video::limited(d)?.apng().map_err(err)?.into_frames()) } else { None }
        }
        _ => None,
    };
    if let Some(frames) = frames {
        let mut media = Media { frames: Vec::new(), delays: Vec::new(), photo: false };
        for f in frames.take(MAX_FRAMES) {
            let f = f.map_err(err)?;
            let (num, den) = f.delay().numer_denom_ms();
            let ms = if den == 0 { 100 } else { num / den.max(1) };
            // (Browsers, and so Discord, show tiny GIF delays as 100 ms.)
            media.delays.push(if ms <= 10 { 100 } else { ms });
            media.frames.push(fit(f.into_buffer(), MAX_ANIM_SIDE));
        }
        return if media.frames.is_empty() { Err("there are no frames in it".into()) } else { Ok(media) };
    }
    let still = crate::net_images::decode_limited(bytes).map_err(err)?.into_rgba8();
    Ok(Media { frames: vec![fit(still, MAX_STILL_SIDE)], delays: vec![0], photo: format == ImageFormat::Jpeg })
}

/// An MP4 video's frames, about [`VIDEO_FRAME_MS`] apart (Windows' or
/// GStreamer's decoder, as video in chat plays).
#[cfg(any(windows, target_os = "linux"))]
fn video(bytes: &[u8]) -> Result<Media, String> {
    if bytes.get(4..8) != Some(b"ftyp") {
        return Err("it isn't a picture, GIF or MP4 video".into());
    }
    let mut media = Media { frames: Vec::new(), delays: Vec::new(), photo: false };
    let (mut next, mut last) = (0i64, None::<i64>);
    let side = MAX_ANIM_SIDE as usize;
    crate::video::mp4_frames(bytes, &|rows| crate::video::fit_within(rows, side, side), &mut |at, picture| {
        let ms = at / 10_000;
        if ms < next {
            return true;
        }
        if let (Some(before), Some(delay)) = (last, media.delays.last_mut()) {
            *delay = (ms - before).clamp(20, 1000) as u32;
        }
        (last, next) = (Some(ms), ms + i64::from(VIDEO_FRAME_MS));
        let [w, h] = picture.size;
        let rgba = picture.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
        if let Some(frame) = RgbaImage::from_raw(w as u32, h as u32, rgba) {
            media.frames.push(frame);
            media.delays.push(VIDEO_FRAME_MS);
        }
        media.frames.len() < MAX_FRAMES
    })?;
    if media.frames.is_empty() { Err("no frames came out of the video".into()) } else { Ok(media) }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn video(_: &[u8]) -> Result<Media, String> {
    Err("it isn't a picture or GIF".into())
}

/// `img`, shrunk (keeping its shape) when its longest side is over `side`.
fn fit(img: RgbaImage, side: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    if w.max(h) <= side {
        return img;
    }
    let k = side as f32 / w.max(h) as f32;
    imageops::resize(&img, ((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1), imageops::FilterType::Triangle)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Pen,
    Highlighter,
    Arrow,
    Box,
    Blur,
    BlackOut,
}

impl Tool {
    /// Covers what's under it (drawn before the lines and boxes).
    fn covers(self) -> bool {
        matches!(self, Tool::Blur | Tool::BlackOut)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub tool: Tool,
    /// Where it goes, as fractions of the original picture (before turning):
    /// a pen's line, or an arrow's or box's two ends.
    pub points: Vec<[f32; 2]>,
    pub color: [u8; 4],
    /// Line width, as a fraction of the picture's shorter side.
    pub width: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Edits {
    /// Meme text, over the top and the bottom of the picture.
    pub top: String,
    pub bottom: String,
    /// Text on a white bar above the picture (a "caption" GIF).
    pub bar: String,
    /// Text size: 1 is the usual.
    pub text_size: f32,
    pub text_color: [u8; 4],
    /// A black outline around the meme text.
    pub outline: bool,
    pub marks: Vec<Mark>,
    /// Quarter turns clockwise.
    pub turns: u8,
    /// The part kept, as fractions of the turned picture: left, top, right, bottom.
    pub crop: Option<[f32; 4]>,
    /// The result's size, a share of the original's.
    pub scale: f32,
    /// The frames kept: the first, and one past the last.
    pub trim: (usize, usize),
    pub speed: f32,
    pub reverse: bool,
    /// Plays forwards then backwards.
    pub boomerang: bool,
}

impl Edits {
    pub fn new(frames: usize) -> Self {
        Self {
            top: String::new(),
            bottom: String::new(),
            bar: String::new(),
            text_size: 1.0,
            text_color: [255, 255, 255, 255],
            outline: true,
            marks: Vec::new(),
            turns: 0,
            crop: None,
            scale: 1.0,
            trim: (0, frames),
            speed: 1.0,
            reverse: false,
            boomerang: false,
        }
    }
}

/// The frames the result shows, in order, with how long each shows (ms):
/// trimmed, reversed, boomeranged and sped up as the edits say.
pub fn timeline(delays: &[u32], e: &Edits) -> Vec<(usize, u32)> {
    let end = e.trim.1.min(delays.len());
    let start = e.trim.0.min(end.saturating_sub(1));
    let mut order: Vec<usize> = (start..end).collect();
    if e.reverse {
        order.reverse();
    }
    if e.boomerang && order.len() > 2 {
        let back: Vec<usize> = order[1..order.len() - 1].iter().rev().copied().collect();
        order.extend(back);
    }
    let speed = if e.speed.is_finite() && e.speed > 0.0 { e.speed } else { 1.0 };
    // GIF delays go in 10 ms steps, and players slow anything under 20 ms to 100.
    order.into_iter().map(|i| (i, ((delays[i] as f32 / speed / 10.0).round() as u32 * 10).max(20))).collect()
}

/// The caption font: Impact where Windows has it, else Discord's heavy
/// Ginto (built in).
pub fn font() -> &'static [u8] {
    static FONT: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    FONT.get_or_init(|| {
        #[cfg(windows)]
        if let Ok(impact) = std::fs::read(crate::style::windows_fonts().join("impact.ttf")) {
            if ttf_parser::Face::parse(&impact, 0).is_ok() {
                return impact;
            }
        }
        crate::style::GINTO_NORD_700.to_vec()
    })
}

/// A frame with the edits drawn in (all but the final size), and how tall
/// the caption bar at its top is.
pub fn render(frame: &RgbaImage, e: &Edits, face: &ttf_parser::Face) -> (RgbaImage, u32) {
    let mut img = frame.clone();
    draw_marks(&mut img, &e.marks);
    for _ in 0..e.turns % 4 {
        img = imageops::rotate90(&img);
    }
    if let Some(c) = e.crop {
        let (w, h) = (img.width() as f32, img.height() as f32);
        let x = (c[0].clamp(0.0, 1.0) * w) as u32;
        let y = (c[1].clamp(0.0, 1.0) * h) as u32;
        let cw = ((c[2].clamp(0.0, 1.0) * w) as u32).saturating_sub(x).max(1);
        let ch = ((c[3].clamp(0.0, 1.0) * h) as u32).saturating_sub(y).max(1);
        img = imageops::crop_imm(&img, x.min(img.width() - 1), y.min(img.height() - 1), cw, ch).to_image();
    }
    captions(img, e, face)
}

/// A mark's box in pixels (x, y, width, height), from its first and last point.
fn mark_box(m: &Mark, w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
    let (a, b) = (m.points.first()?, m.points.last()?);
    let px = |v: f32, side: u32| (v.clamp(0.0, 1.0) * side as f32).round() as u32;
    let (x0, x1) = (px(a[0].min(b[0]), w), px(a[0].max(b[0]), w));
    let (y0, y1) = (px(a[1].min(b[1]), h), px(a[1].max(b[1]), h));
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
}

fn draw_marks(img: &mut RgbaImage, marks: &[Mark]) {
    let (w, h) = img.dimensions();
    // Blur and black-out first: a line drawn over them stays on top.
    for m in marks.iter().filter(|m| m.tool.covers()) {
        let Some((x, y, bw, bh)) = mark_box(m, w, h) else { continue };
        if m.tool == Tool::BlackOut {
            for py in y..y + bh {
                for px in x..x + bw {
                    img.put_pixel(px, py, Rgba([0, 0, 0, 255]));
                }
            }
        } else {
            // Shrunk to blocks and grown back smooth: no text survives it.
            let part = imageops::crop_imm(img, x, y, bw, bh).to_image();
            let block = (bw.max(bh) / 12).max(8);
            let small = imageops::resize(&part, (bw / block).max(1), (bh / block).max(1), imageops::FilterType::Triangle);
            imageops::replace(img, &imageops::resize(&small, bw, bh, imageops::FilterType::Triangle), i64::from(x), i64::from(y));
        }
    }
    let drawn: Vec<&Mark> = marks.iter().filter(|m| !m.tool.covers() && !m.points.is_empty()).collect();
    let Some(mut pm) = (!drawn.is_empty()).then(|| to_pixmap(img)).flatten() else { return };
    let side = w.min(h) as f32;
    let at = |p: [f32; 2]| (p[0] * w as f32, p[1] * h as f32);
    for m in drawn {
        let [r, g, b, a] = m.color;
        let (alpha, width) = if m.tool == Tool::Highlighter { (a.min(110), m.width * side * 3.0) } else { (a, m.width * side) };
        let mut paint = sk::Paint::default();
        paint.set_color_rgba8(r, g, b, alpha);
        paint.anti_alias = true;
        let stroke = sk::Stroke { width: width.max(1.0), line_cap: sk::LineCap::Round, line_join: sk::LineJoin::Round, ..Default::default() };
        let mut pb = sk::PathBuilder::new();
        let (first, last) = (at(m.points[0]), at(m.points[m.points.len() - 1]));
        match m.tool {
            Tool::Pen | Tool::Highlighter => {
                pb.move_to(first.0, first.1);
                for p in &m.points[1..] {
                    let (x, y) = at(*p);
                    pb.line_to(x, y);
                }
                // (A click alone is a dot.)
                if m.points.len() == 1 {
                    pb.line_to(first.0 + 0.01, first.1);
                }
            }
            Tool::Box => {
                pb.move_to(first.0, first.1);
                pb.line_to(last.0, first.1);
                pb.line_to(last.0, last.1);
                pb.line_to(first.0, last.1);
                pb.close();
            }
            Tool::Arrow => {
                pb.move_to(first.0, first.1);
                pb.line_to(last.0, last.1);
                let angle = (last.1 - first.1).atan2(last.0 - first.0);
                let head = (stroke.width * 4.0).max(12.0);
                for turn in [2.6f32, -2.6] {
                    pb.move_to(last.0, last.1);
                    pb.line_to(last.0 + head * (angle + turn).cos(), last.1 + head * (angle + turn).sin());
                }
            }
            Tool::Blur | Tool::BlackOut => {}
        }
        if let Some(path) = pb.finish() {
            pm.stroke_path(&path, &paint, &stroke, sk::Transform::identity(), None);
        }
    }
    *img = from_pixmap(&pm);
}

fn to_pixmap(img: &RgbaImage) -> Option<sk::Pixmap> {
    let mut data = img.as_raw().clone();
    for p in data.chunks_exact_mut(4) {
        let a = u16::from(p[3]);
        if a < 255 {
            for c in &mut p[..3] {
                *c = ((u16::from(*c) * a + 127) / 255) as u8;
            }
        }
    }
    sk::Pixmap::from_vec(data, sk::IntSize::from_wh(img.width(), img.height())?)
}

fn from_pixmap(pm: &sk::Pixmap) -> RgbaImage {
    let data = pm.pixels().iter().flat_map(|p| {
        let c = p.demultiply();
        [c.red(), c.green(), c.blue(), c.alpha()]
    });
    RgbaImage::from_raw(pm.width(), pm.height(), data.collect()).expect("a pixmap's size")
}

/// Lines of text to draw: the lines, their size (px), where the first line's
/// top is, the colour, and the outline's width (0: none).
struct TextBlock {
    lines: Vec<String>,
    size: f32,
    top: f32,
    color: [u8; 4],
    outline: f32,
}

/// The caption bar above the picture and the meme text on it.
fn captions(img: RgbaImage, e: &Edits, face: &ttf_parser::Face) -> (RgbaImage, u32) {
    let (w, h) = img.dimensions();
    let size = |share: f32| (share * e.text_size.clamp(0.2, 4.0)).max(8.0);
    let line_h = |s: f32| line_height(face, s);
    let mut blocks = Vec::new();
    let mut bar = 0;
    let mut out = img;
    let bar_text = e.bar.trim();
    if !bar_text.is_empty() {
        let (lines, s) = fit_lines(face, bar_text, size(w as f32 * 0.075), w as f32 * 0.92, 6);
        bar = (lines.len() as f32 * line_h(s) + s * 0.8).ceil() as u32;
        let mut tall = RgbaImage::from_pixel(w, h + bar, Rgba([255, 255, 255, 255]));
        imageops::replace(&mut tall, &out, 0, i64::from(bar));
        out = tall;
        blocks.push(TextBlock { lines, size: s, top: s * 0.4, color: [0, 0, 0, 255], outline: 0.0 });
    }
    for (text, at_top) in [(e.top.trim(), true), (e.bottom.trim(), false)] {
        if text.is_empty() {
            continue;
        }
        let (lines, s) = fit_lines(face, text, size(h as f32 * 0.12), w as f32 * 0.94, 4);
        let height = lines.len() as f32 * line_h(s);
        let top = if at_top { bar as f32 + s * 0.12 } else { (bar + h) as f32 - height - s * 0.12 };
        blocks.push(TextBlock { lines, size: s, top, color: e.text_color, outline: if e.outline { s * 0.12 } else { 0.0 } });
    }
    if blocks.is_empty() {
        return (out, bar);
    }
    let Some(mut pm) = to_pixmap(&out) else { return (out, bar) };
    for b in &blocks {
        draw_text(&mut pm, face, b);
    }
    (from_pixmap(&pm), bar)
}

fn scale_of(face: &ttf_parser::Face, size: f32) -> f32 {
    size / f32::from(face.units_per_em().max(1))
}

fn line_height(face: &ttf_parser::Face, size: f32) -> f32 {
    (f32::from(face.ascender()) - f32::from(face.descender())) * scale_of(face, size)
}

fn text_width(face: &ttf_parser::Face, text: &str, size: f32) -> f32 {
    let units: f32 = text.chars().map(|c| face.glyph_index(c).and_then(|g| face.glyph_hor_advance(g)).map_or(0.0, f32::from)).sum();
    units * scale_of(face, size)
}

/// `text` in lines no wider than `width` (a word too long for a line gets
/// one of its own), breaking where you did too.
fn wrap(face: &ttf_parser::Face, text: &str, size: f32, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let longer = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if !line.is_empty() && text_width(face, &longer, size) > width {
                lines.push(std::mem::replace(&mut line, word.to_string()));
            } else {
                line = longer;
            }
        }
        lines.push(line);
    }
    lines
}

/// [`wrap`] at the largest size up to `size` where every line fits and there
/// are at most `max_lines`.
fn fit_lines(face: &ttf_parser::Face, text: &str, mut size: f32, width: f32, max_lines: usize) -> (Vec<String>, f32) {
    loop {
        let lines = wrap(face, text, size, width);
        if size <= 8.0 || (lines.len() <= max_lines && lines.iter().all(|l| text_width(face, l, size) <= width)) {
            return (lines, size);
        }
        size = (size * 0.9).max(8.0);
    }
}

/// A glyph's outline into a path, placed at a pen position.
struct Outline<'a> {
    pb: &'a mut sk::PathBuilder,
    x: f32,
    baseline: f32,
    scale: f32,
}

impl Outline<'_> {
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x + x * self.scale, self.baseline - y * self.scale)
    }
}

impl ttf_parser::OutlineBuilder for Outline<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.pb.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.pb.line_to(x, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let ((x1, y1), (x, y)) = (self.at(x1, y1), self.at(x, y));
        self.pb.quad_to(x1, y1, x, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let ((x1, y1), (x2, y2), (x, y)) = (self.at(x1, y1), self.at(x2, y2), self.at(x, y));
        self.pb.cubic_to(x1, y1, x2, y2, x, y);
    }
    fn close(&mut self) {
        self.pb.close();
    }
}

/// Lines centred across the picture, outline first, then the letters.
fn draw_text(pm: &mut sk::Pixmap, face: &ttf_parser::Face, b: &TextBlock) {
    let scale = scale_of(face, b.size);
    let line_h = line_height(face, b.size);
    let mut pb = sk::PathBuilder::new();
    for (i, line) in b.lines.iter().enumerate() {
        let mut x = (pm.width() as f32 - text_width(face, line, b.size)) / 2.0;
        let baseline = b.top + i as f32 * line_h + f32::from(face.ascender()) * scale;
        for c in line.chars() {
            let Some(g) = face.glyph_index(c) else { continue };
            face.outline_glyph(g, &mut Outline { pb: &mut pb, x, baseline, scale });
            x += face.glyph_hor_advance(g).map_or(0.0, f32::from) * scale;
        }
    }
    let Some(path) = pb.finish() else { return };
    let mut paint = sk::Paint::default();
    paint.anti_alias = true;
    if b.outline > 0.0 {
        paint.set_color_rgba8(0, 0, 0, 255);
        let stroke = sk::Stroke { width: b.outline * 2.0, line_join: sk::LineJoin::Round, ..Default::default() };
        pm.stroke_path(&path, &paint, &stroke, sk::Transform::identity(), None);
    }
    let [r, g, bl, a] = b.color;
    paint.set_color_rgba8(r, g, bl, a);
    pm.fill_path(&path, &paint, sk::FillRule::Winding, sk::Transform::identity(), None);
}

pub struct Exported {
    pub bytes: Vec<u8>,
    pub ext: &'static str,
    /// What was given up to fit under the limit, to tell you.
    pub note: Option<String>,
}

/// The edited file: a GIF when more than one frame is left, else a PNG (a
/// JPEG for a photo, or when a PNG is too big). Over `max` bytes, it's made
/// smaller until it fits.
pub fn export(media: &Media, e: &Edits, face: &ttf_parser::Face, max: usize) -> Result<Exported, String> {
    let timeline = timeline(&media.delays, e);
    let mut rendered: HashMap<usize, RgbaImage> = HashMap::new();
    for (i, _) in &timeline {
        rendered.entry(*i).or_insert_with(|| render(&media.frames[*i], e, face).0);
    }
    let Some((w0, h0)) = timeline.first().map(|(i, _)| rendered[i].dimensions()) else { return Err("there's nothing left to save".into()) };
    let wanted = if e.scale.is_finite() { e.scale.clamp(0.05, 1.0) } else { 1.0 };
    let mut scale = wanted;
    for _ in 0..10 {
        let (w, h) = (((w0 as f32 * scale).round() as u32).max(1), ((h0 as f32 * scale).round() as u32).max(1));
        let sized = |i: usize| if (w, h) == (w0, h0) { rendered[&i].clone() } else { imageops::resize(&rendered[&i], w, h, imageops::FilterType::Triangle) };
        let (bytes, ext) = if timeline.len() > 1 {
            (encode_gif(timeline.iter().map(|(i, ms)| (sized(*i), *ms)))?, "gif")
        } else {
            let img = sized(timeline[0].0);
            match (!media.photo).then(|| encode_png(&img)).transpose()? {
                Some(png) if png.len() <= max => (png, "png"),
                _ => (encode_jpeg(&img)?, "jpg"),
            }
        };
        if bytes.len() <= max {
            let shrunk = scale < wanted * 0.999;
            let note = shrunk.then(|| crate::i18n::trf("Made smaller to fit the 10 MB limit: {w} × {h} px.", &[("w", &w), ("h", &h)]));
            return Ok(Exported { bytes, ext, note });
        }
        // Smaller by about as much as it's over.
        scale *= ((max as f32 / bytes.len() as f32).sqrt() * 0.92).min(0.9);
    }
    Err("it's still over 10 MB, even made much smaller".into())
}

fn encode_gif(frames: impl Iterator<Item = (RgbaImage, u32)>) -> Result<Vec<u8>, String> {
    use image::codecs::gif::{GifEncoder, Repeat};
    let mut out = Vec::new();
    {
        // (Speed 6 of 1–30: better colours than the stickers' 10, still quick.)
        let mut gif = GifEncoder::new_with_speed(&mut out, 6);
        gif.set_repeat(Repeat::Infinite).map_err(|e| e.to_string())?;
        for (img, ms) in frames {
            gif.encode_frame(image::Frame::from_parts(img, 0, 0, image::Delay::from_numer_denom_ms(ms, 1))).map_err(|e| e.to_string())?;
        }
    }
    Ok(out)
}

fn encode_png(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

fn encode_jpeg(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let rgb = image::DynamicImage::ImageRgba8(img.clone()).to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90).encode_image(&rgb).map_err(|e| e.to_string())?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face() -> ttf_parser::Face<'static> {
        ttf_parser::Face::parse(crate::style::GINTO_NORD_700, 0).unwrap()
    }

    fn gray(w: u32, h: u32, v: u8) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba([v, v, v, 255]))
    }

    #[test]
    fn trim_reverse_boomerang_and_speed_make_the_timeline() {
        let delays = [100, 100, 100, 100, 100];
        let mut e = Edits::new(5);
        e.trim = (1, 4);
        assert_eq!(timeline(&delays, &e), vec![(1, 100), (2, 100), (3, 100)]);
        e.reverse = true;
        e.boomerang = true;
        assert_eq!(timeline(&delays, &e).iter().map(|f| f.0).collect::<Vec<_>>(), vec![3, 2, 1, 2]);
        e.speed = 2.0;
        assert!(timeline(&delays, &e).iter().all(|f| f.1 == 50));
        // Never under 20 ms, which players would slow to 100.
        e.speed = 10.0;
        assert!(timeline(&delays, &e).iter().all(|f| f.1 == 20));
        // A trim past the end keeps the last frame.
        e.trim = (9, 9);
        assert_eq!(timeline(&delays, &Edits { trim: (9, 9), ..Edits::new(5) }), vec![(4, 100)]);
    }

    #[test]
    fn meme_text_is_white_with_a_black_outline_and_a_caption_bar_goes_on_top() {
        let face = face();
        let mut e = Edits::new(1);
        e.top = "TOP TEXT".into();
        e.bottom = "bottom text that is long enough to need two lines here".into();
        let (img, bar) = render(&gray(400, 300, 128), &e, &face);
        if let Some(dir) = std::env::var_os("MEDIA_EDIT_SHOTS") {
            img.save(std::path::Path::new(&dir).join("meme.png")).unwrap();
        }
        assert_eq!((img.dimensions(), bar), ((400, 300), 0));
        let pixels = |y0: u32, y1: u32| (y0..y1).flat_map(|y| (0..400).map(move |x| (x, y))).map(|(x, y)| img.get_pixel(x, y).0).collect::<Vec<_>>();
        let top = pixels(0, 60);
        assert!(top.iter().any(|p| p[..3] == [255, 255, 255]) && top.iter().any(|p| p[..3] == [0, 0, 0]));
        assert!(pixels(240, 300).iter().any(|p| p[..3] == [255, 255, 255]));
        // The middle stays as it was.
        assert!(pixels(90, 110).iter().all(|p| p[..3] == [128, 128, 128]));
        e.top.clear();
        e.bottom.clear();
        e.bar = "when the code compiles first try".into();
        let (img, bar) = render(&gray(400, 300, 128), &e, &face);
        assert!(bar > 20 && img.height() == 300 + bar);
        assert_eq!(img.get_pixel(2, 2).0, [255, 255, 255, 255]);
        assert!((0..400).any(|x| img.get_pixel(x, bar / 2).0[..3] == [0, 0, 0]));
        assert_eq!(img.get_pixel(200, bar + 150).0, [128, 128, 128, 255]);
    }

    #[test]
    fn black_out_and_blur_hide_what_is_under_them() {
        let face = face();
        // Stripes one pixel apart: text-like detail.
        let mut img = RgbaImage::new(200, 100);
        for (x, _, p) in img.enumerate_pixels_mut() {
            *p = if x % 2 == 0 { Rgba([255, 255, 255, 255]) } else { Rgba([0, 0, 0, 255]) };
        }
        let mut e = Edits::new(1);
        e.marks.push(Mark { tool: Tool::BlackOut, points: vec![[0.0, 0.0], [0.25, 1.0]], color: [255, 0, 0, 255], width: 0.01 });
        e.marks.push(Mark { tool: Tool::Blur, points: vec![[1.0, 1.0], [0.5, 0.0]], color: [255, 0, 0, 255], width: 0.01 });
        let (out, _) = render(&img, &e, &face);
        assert!((0..50).all(|x| out.get_pixel(x, 50).0 == [0, 0, 0, 255]));
        // Blurred: neighbours no longer flip between black and white.
        assert!((110..190).all(|x| out.get_pixel(x, 50).0[0].abs_diff(out.get_pixel(x + 1, 50).0[0]) < 60));
        assert_eq!(out.get_pixel(60, 50).0, img.get_pixel(60, 50).0);
    }

    #[test]
    fn turning_and_cropping_follow_the_picture() {
        let face = face();
        let mut e = Edits::new(1);
        e.turns = 1;
        e.crop = Some([0.0, 0.0, 0.5, 1.0]);
        let (out, _) = render(&gray(300, 100, 50), &e, &face);
        assert_eq!(out.dimensions(), (50, 300));
    }

    #[test]
    fn a_big_gif_is_made_smaller_to_fit_and_says_so() {
        let face = face();
        // Noise compresses badly: 20 frames of it.
        let mut seed = 1u32;
        let frames: Vec<RgbaImage> = (0..20)
            .map(|_| {
                RgbaImage::from_fn(240, 240, |_, _| {
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                    let v = (seed >> 16) as u8;
                    Rgba([v, v.wrapping_mul(3), v.wrapping_mul(7), 255])
                })
            })
            .collect();
        let media = Media { delays: vec![100; frames.len()], frames, photo: false };
        let e = Edits::new(20);
        let full = export(&media, &e, &face, MAX_BYTES).unwrap();
        assert_eq!((full.ext, full.note.is_none()), ("gif", true));
        let small = export(&media, &e, &face, full.bytes.len() / 3).unwrap();
        assert!(small.bytes.len() <= full.bytes.len() / 3 && small.note.is_some());
        let gif = decode(&small.bytes).unwrap();
        assert_eq!(gif.frames.len(), 20);
        assert!(gif.frames[0].width() < 240);
        // One frame left: a PNG.
        let one = export(&media, &Edits { trim: (3, 4), ..Edits::new(20) }, &face, MAX_BYTES).unwrap();
        assert_eq!(one.ext, "png");
    }
}
