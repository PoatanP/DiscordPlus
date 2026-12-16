//! The wallpaper picked in Settings → Customize: a still picture, an
//! animation (GIF, APNG, animated WebP) or a video, read from this PC on a
//! thread of its own. Only the frame on screen is in memory, however long the
//! file is. (A theme's wallpaper is a link: see `backend::fetch_wallpaper`.)

use eframe::egui::{self, ColorImage};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const VIDEO_EXTS: [&str; 5] = ["mp4", "m4v", "mov", "webm", "wmv"];

/// A moving wallpaper is kept within this: every frame is scaled on the CPU
/// and sent to the GPU.
const MAX_SIZE: (usize, usize) = (1920, 1080);
/// The least time between two frames shown: 30 a second, with room for
/// timestamps that are a little off.
const MIN_STEP: Duration = Duration::from_millis(30);
/// Further behind than this, it goes on from where it is instead of rushing.
const LATE: Duration = Duration::from_millis(200);

#[derive(Default)]
struct Shared {
    /// The newest frame not yet shown, or why there is none.
    frame: Mutex<Option<Result<ColorImage, String>>>,
    paused: AtomicBool,
    stop: AtomicBool,
}

impl Shared {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn put(&self, frame: Result<ColorImage, String>) {
        *self.frame.lock().unwrap_or_else(|e| e.into_inner()) = Some(frame);
    }
}

/// Plays until it's dropped.
pub struct Player {
    shared: Arc<Shared>,
    thread: Option<std::thread::Thread>,
}

impl Drop for Player {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.wake();
    }
}

impl Player {
    /// `picked` is `<blur in percent>:<path>`.
    pub fn start(ctx: &egui::Context, picked: &str) -> Self {
        let shared = Arc::new(Shared::default());
        let (blur, path) = picked.split_once(':').unwrap_or(("0", picked));
        let reel = Reel { shared: shared.clone(), ctx: ctx.clone(), blur: blur.parse().unwrap_or(0.0), start: Cell::new(None), shown: Cell::new(None) };
        let path = path.to_string();
        let spawned = std::thread::Builder::new().name("wallpaper".into()).spawn(move || {
            if let Err(e) = crate::net_images::survive_panic("wallpaper", || reel.play(&path)) {
                reel.shared.put(Err(e));
                reel.ctx.request_repaint();
            }
        });
        let thread = spawned.map(|handle| handle.thread().clone()).inspect_err(|e| shared.put(Err(e.to_string()))).ok();
        Self { shared, thread }
    }

    /// Paused, it stays on its frame and decodes nothing.
    pub fn pause(&self, paused: bool) {
        if self.shared.paused.swap(paused, Ordering::Relaxed) != paused {
            self.wake();
        }
    }

    pub fn take(&self) -> Option<Result<ColorImage, String>> {
        self.shared.frame.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    fn wake(&self) {
        if let Some(thread) = &self.thread {
            thread.unpark();
        }
    }
}

/// The thread's side of a [`Player`].
struct Reel {
    shared: Arc<Shared>,
    ctx: egui::Context,
    blur: f32,
    /// When this round began (None: nothing has been shown yet).
    start: Cell<Option<Instant>>,
    /// How far into the round the last frame shown was.
    shown: Cell<Option<Duration>>,
}

impl Reel {
    /// Whether a frame this far into the round is shown, or comes too soon
    /// after the last one.
    fn wants(&self, at: Duration) -> bool {
        self.shown.get().is_none_or(|last| at.saturating_sub(last) >= MIN_STEP)
    }

    /// Shows a frame when its time in the round has come; false once the
    /// player is gone. The very first one shows at once, even when paused.
    fn show(&self, frame: ColorImage, at: Duration) -> bool {
        while let Some(start) = self.start.get() {
            let left = (start + at).saturating_duration_since(Instant::now());
            if self.shared.stopped() {
                return false;
            } else if self.shared.paused.load(Ordering::Relaxed) {
                std::thread::park();
            } else if !left.is_zero() {
                std::thread::park_timeout(left);
            } else {
                break;
            }
        }
        let now = Instant::now();
        if self.start.get().is_none_or(|start| now.saturating_duration_since(start + at) > LATE) {
            self.start.set(now.checked_sub(at));
        }
        self.shown.set(Some(at));
        self.shared.put(Ok(frame));
        self.ctx.request_repaint();
        !self.shared.stopped()
    }

    fn play(&self, path: &str) -> Result<(), String> {
        let ext = std::path::Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
        let video = VIDEO_EXTS.contains(&ext.as_str());
        loop {
            self.shown.set(None);
            let (frames, lasted) = if video { self.play_video(path)? } else { self.play_animation(path)? };
            match frames {
                _ if self.shared.stopped() => return Ok(()),
                0 if video => return Err("there's no picture in this video".into()),
                0 => {
                    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
                    self.show(crate::backend::decode_wallpaper(&bytes, self.blur)?, Duration::ZERO);
                    return Ok(());
                }
                // A still stays as it is; anything else goes round again.
                1 => return Ok(()),
                _ => self.start.set(self.start.get().map(|start| start + lasted)),
            }
        }
    }

    /// Plays a GIF, APNG or animated WebP once: how many frames it showed
    /// (none: the file isn't an animation), and how long it lasted.
    fn play_animation(&self, path: &str) -> Result<(usize, Duration), String> {
        use image::codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder};
        use image::{AnimationDecoder, ImageFormat};
        const STILL: (usize, Duration) = (0, Duration::ZERO);
        let text = |e: image::ImageError| format!("not a picture RustCord can show ({e})");
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let reader = image::ImageReader::new(std::io::BufReader::new(file)).with_guessed_format().map_err(|e| e.to_string())?;
        let format = reader.format();
        let file = reader.into_inner();
        let frames = match format {
            Some(ImageFormat::Gif) => crate::video::limited(GifDecoder::new(file).map_err(text)?)?.into_frames(),
            Some(ImageFormat::WebP) => {
                let decoder = WebPDecoder::new(file).map_err(text)?;
                if !decoder.has_animation() {
                    return Ok(STILL);
                }
                crate::video::limited(decoder)?.into_frames()
            }
            Some(ImageFormat::Png) => {
                let decoder = PngDecoder::with_limits(file, crate::net_images::picture_limits()).map_err(text)?;
                if !decoder.is_apng().map_err(text)? {
                    return Ok(STILL);
                }
                crate::video::limited(decoder)?.apng().map_err(text)?.into_frames()
            }
            _ => return Ok(STILL),
        };
        let (mut count, mut at) = (0, Duration::ZERO);
        for frame in frames {
            let frame = frame.map_err(text)?;
            let delay = Duration::from(frame.delay());
            if self.wants(at) {
                let picture = frame.into_buffer();
                let size = [picture.width() as usize, picture.height() as usize];
                let picture = fitted(size, self.blur, |w, h| crate::video::scale_within(size[0], size[1], picture.into_raw(), w, h));
                if !self.show(picture, at) {
                    break;
                }
            }
            count += 1;
            // (Browsers give tiny delays 100 ms.)
            at += if delay <= Duration::from_millis(10) { Duration::from_millis(100) } else { delay };
        }
        Ok((count, at))
    }

    /// Plays a video once, without its sound: how many frames it has, and how
    /// long it lasted.
    // ponytail: the file is opened again for every round, a blink at the loop
    // point; seeking back to the start would hide it.
    #[cfg(any(windows, target_os = "linux"))]
    fn play_video(&self, path: &str) -> Result<(usize, Duration), String> {
        use crate::video::{fit_within, mp4_frames_ctl, FrameRows, MediaSrc};
        std::fs::metadata(path).map_err(|e| e.to_string())?;
        // Where the last frame was and how long after the one before. A frame
        // is scaled before its time is told, so whether it will be shown goes
        // by when it should come.
        let last = Cell::new((Duration::ZERO, Duration::ZERO));
        let count = Cell::new(0);
        let scale = |frame: &FrameRows| {
            let (at, step) = last.get();
            if self.wants(at + step) { fitted(frame.size, self.blur, |w, h| fit_within(frame, w, h)) } else { ColorImage::default() }
        };
        mp4_frames_ctl(MediaSrc::Url(path), &scale, &mut || None, &mut |_| {}, &mut |at, picture| {
            let at = Duration::from_nanos(at.max(0) as u64 * 100);
            last.set((at, at.saturating_sub(last.get().0)));
            count.set(count.get() + 1);
            if picture.size[0] == 0 { !self.shared.stopped() } else { self.show(picture, at) }
        })
        .map_err(|e| format!("this video can't be played ({e})"))?;
        let (at, step) = last.get();
        Ok((count.get(), at + step))
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    fn play_video(&self, _: &str) -> Result<(usize, Duration), String> {
        Err("video wallpapers play on Windows and Linux only".into())
    }
}

/// A frame of `size` pixels as `scale` fits it into a width and height, and
/// blurred (in percent) like `backend::decode_wallpaper` blurs a still.
fn fitted(size: [usize; 2], blur: f32, scale: impl FnOnce(usize, usize) -> ColorImage) -> ColorImage {
    let smaller = if blur > 0.0 { 1.0 + blur / 10.0 } else { 1.0 };
    let side = |px: usize, max: usize| ((px.min(max) as f32 / smaller) as usize).max(1);
    let frame = scale(side(size[0], MAX_SIZE.0), side(size[1], MAX_SIZE.1));
    if blur <= 0.0 {
        return frame;
    }
    let [w, h] = frame.size;
    let Some(picture) = image::RgbaImage::from_raw(w as u32, h as u32, frame.as_raw().to_vec()) else { return frame };
    ColorImage::from_rgba_premultiplied(frame.size, &image::imageops::blur(&picture, 1.0 + blur / 25.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("rustcord-wallpaper-{}-{name}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn next(player: &Player) -> Result<ColorImage, String> {
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            if let Some(frame) = player.take() {
                return frame;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("no frame came");
    }

    fn gif() -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
        for red in [0, 255] {
            let picture = image::RgbaImage::from_pixel(40, 20, image::Rgba([red, 0, 0, 255]));
            encoder.encode_frame(image::Frame::from_parts(picture, 0, 0, image::Delay::from_numer_denom_ms(60, 1))).unwrap();
        }
        drop(encoder);
        bytes
    }

    #[test]
    fn a_gif_goes_round_and_stands_still_while_paused() {
        let path = file("loop.gif", &gif());
        let player = Player::start(&egui::Context::default(), &format!("0:{}", path.display()));
        let reds: Vec<bool> = (0..5).map(|_| next(&player).unwrap().pixels[0].r() > 128).collect();
        assert_eq!(reds, [false, true, false, true, false]);
        player.pause(true);
        std::thread::sleep(Duration::from_millis(100));
        player.take();
        std::thread::sleep(Duration::from_millis(250));
        assert!(player.take().is_none());
        player.pause(false);
        assert!(next(&player).is_ok());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_still_shows_once_even_when_paused_and_junk_says_why() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(30, 10).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let path = file("still.png", png.get_ref());
        let player = Player::start(&egui::Context::default(), &format!("0:{}", path.display()));
        player.pause(true);
        assert_eq!(next(&player).unwrap().size, [30, 10]);
        let junk = file("junk.gif", b"hello");
        assert!(next(&Player::start(&egui::Context::default(), &format!("0:{}", junk.display()))).is_err());
        assert!(next(&Player::start(&egui::Context::default(), "0:C:/no/such/file.mp4")).is_err());
        let _ = (std::fs::remove_file(path), std::fs::remove_file(junk));
    }

    #[cfg(windows)]
    #[test]
    fn a_video_goes_round() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/video-and-four-audio-tracks-third-enabled.mp4");
        let player = Player::start(&egui::Context::default(), &format!("0:{path}"));
        // (More frames than the clip has.)
        assert!((0..40).all(|_| next(&player).unwrap().size == [64, 64]));
    }

    #[test]
    fn big_frames_shrink_and_blurred_ones_more() {
        let plain = |w, h| ColorImage::new([w, h], egui::Color32::WHITE);
        assert_eq!(fitted([3840, 2160], 0.0, plain).size, [1920, 1080]);
        assert_eq!(fitted([3840, 2160], 100.0, plain).size, [174, 98]);
        assert_eq!(fitted([320, 240], 0.0, plain).size, [320, 240]);
    }
}
