//! Inline playback of animated stickers and emoji (TGS through [`crate::lottie`]),
//! GIFs (MP4), and video stickers (WebM) through Windows Media Foundation, like
//! Telegram Desktop's `Lottie::SinglePlayer` and `Media::Streaming` autoplay in
//! chats. Each visible animation has a decoder thread; it stops about a second
//! after the animation was last painted.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use gpui_kit::{
    AnyElement, App, Bounds, Corners, IntoElement as _, Pixels, RenderImage, Styled as _, Window,
    canvas, point, px, size,
};

use crate::session::MediaThumb;

/// Telegram's TGS size cap is 64 KB; video stickers are at most 256 KB.
const STICKER_MAX_BYTES: i64 = 1024 * 1024;
/// "Autoplay GIFs" applies to animations up to this size.
const GIF_MAX_BYTES: i64 = 10 * 1024 * 1024;
const DISK_CACHE_LIMIT: usize = 300;
const IDLE_STOP: Duration = Duration::from_millis(1500);
/// Retired frames stay in the atlas for a couple of paints before release.
const RETIRED_KEEP: usize = 2;
/// Poll interval of a player resting on one frame.
const REST_POLL: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Kind {
    Lottie,
    Mp4,
    WebM,
    /// A static WebP or PNG custom emoji, decoded once.
    Image,
}

impl Kind {
    fn extension(self) -> &'static str {
        match self {
            Self::Lottie => "tgs",
            Self::Mp4 => "mp4",
            Self::WebM => "webm",
            Self::Image => "webp",
        }
    }
}

/// The playable kind of a document, if Phoenixgram autoplays it.
pub(crate) fn kind(thumb: &MediaThumb) -> Option<Kind> {
    let kind = match thumb.mime.as_str() {
        "application/x-tgsticker" => Kind::Lottie,
        "video/mp4" if thumb.is_gif => Kind::Mp4,
        "video/webm" if thumb.is_sticker => Kind::WebM,
        "image/webp" | "image/png" if thumb.is_custom_emoji => Kind::Image,
        _ => return None,
    };
    let limit = if thumb.is_gif {
        GIF_MAX_BYTES
    } else {
        STICKER_MAX_BYTES
    };
    (thumb.size > 0 && thumb.size <= limit).then_some(kind)
}

fn cache_dir() -> Option<PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        let test_dc = std::env::var("PHOENIXGRAM_TEST_API").as_deref() == Ok("1");
        let dirs = directories::ProjectDirs::from("", "", "Phoenixgram")?;
        let dir = dirs
            .data_local_dir()
            .join("mtproto")
            .join(if test_dc { "test" } else { "production" })
            .join("cache")
            .join("animations");
        std::fs::create_dir_all(&dir).ok()?;
        Some(dir)
    })
    .clone()
}

fn cache_path(doc_id: i64, kind: Kind) -> Option<PathBuf> {
    Some(cache_dir()?.join(format!("{doc_id}.{}", kind.extension())))
}

/// Downloaded animation files, kept on disk under the profile cache.
#[derive(Default)]
pub(crate) struct MediaFiles {
    ready: HashMap<i64, PathBuf>,
    pending: HashSet<i64>,
    failed: HashSet<i64>,
}

impl MediaFiles {
    /// The cached file, checking the disk cache once per document.
    pub(crate) fn path(&mut self, thumb: &MediaThumb, kind: Kind) -> Option<PathBuf> {
        if let Some(path) = self.ready.get(&thumb.doc_id) {
            return Some(path.clone());
        }
        let path = cache_path(thumb.doc_id, kind)?;
        let complete = std::fs::metadata(&path).is_ok_and(|meta| meta.len() as i64 == thumb.size);
        complete.then(|| {
            self.ready.insert(thumb.doc_id, path.clone());
            path
        })
    }

    pub(crate) fn ready(&self, doc_id: i64) -> Option<&PathBuf> {
        self.ready.get(&doc_id)
    }

    /// Whether the file should be requested now (not cached, pending, or failed).
    pub(crate) fn should_request(&mut self, thumb: &MediaThumb, kind: Kind) -> bool {
        if self.failed.contains(&thumb.doc_id) || self.pending.contains(&thumb.doc_id) {
            return false;
        }
        if self.path(thumb, kind).is_some() {
            return false;
        }
        self.pending.insert(thumb.doc_id)
    }

    /// Stores a downloaded file atomically and prunes the cache. Returns the path.
    pub(crate) fn store(
        &mut self,
        doc_id: i64,
        kind: Kind,
        bytes: Option<Vec<u8>>,
    ) -> Option<PathBuf> {
        self.pending.remove(&doc_id);
        let stored = bytes.and_then(|bytes| {
            let path = cache_path(doc_id, kind)?;
            let temp = path.with_extension("part");
            std::fs::write(&temp, bytes).ok()?;
            std::fs::rename(&temp, &path).ok()?;
            Some(path)
        });
        match &stored {
            Some(path) => {
                self.ready.insert(doc_id, path.clone());
                prune_cache();
            }
            None => {
                self.failed.insert(doc_id);
            }
        }
        stored
    }
}

fn prune_cache() {
    let Some(dir) = cache_dir() else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<_> = entries
        .flatten()
        .filter_map(|entry| {
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some((modified, entry.path()))
        })
        .collect();
    if files.len() <= DISK_CACHE_LIMIT {
        return;
    }
    files.sort_unstable();
    for (_, path) in files.iter().take(files.len() - DISK_CACHE_LIMIT) {
        let _ = std::fs::remove_file(path);
    }
}

/// How a player advances (`Ui::CustomEmoji` `forceFirstFrame` and
/// `LimitedLoopsEmoji`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Playback {
    Loop,
    /// The first frame only, for paused autoplay.
    Still,
    /// Plays this many loops, then rests on the first frame.
    Loops(u8),
}

/// What to play: the cached file, an optional text-color tint (`0xRRGGBB`, for
/// custom emoji with `text_color`), and the playback mode.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Source {
    pub doc_id: i64,
    pub kind: Kind,
    pub path: PathBuf,
    pub tint: Option<u32>,
    pub playback: Playback,
}

type Key = (i64, u32, u32, Option<u32>, Playback);

struct Player {
    latest: Arc<Mutex<Option<Arc<RenderImage>>>>,
    shown: Option<Arc<RenderImage>>,
    retired: VecDeque<Arc<RenderImage>>,
    seen: Arc<AtomicU64>,
    generation: u64,
}

#[derive(Default)]
struct Registry {
    players: HashMap<Key, Player>,
    with_frames: HashSet<i64>,
    notifier: Option<async_channel::Sender<()>>,
    generation: u64,
}

fn players() -> &'static Mutex<Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(Registry::default()))
}

fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// Whether any player for the document has produced a frame, so the static
/// preview underneath can be dropped.
pub(crate) fn has_frame(doc_id: i64) -> bool {
    players()
        .lock()
        .is_ok_and(|registry| registry.with_frames.contains(&doc_id))
}

/// A canvas playing the animation at its bounds' physical size.
pub(crate) fn element(
    doc_id: i64,
    kind: Kind,
    path: PathBuf,
    width: f32,
    height: f32,
) -> AnyElement {
    let source = Source {
        doc_id,
        kind,
        path,
        tint: None,
        playback: Playback::Loop,
    };
    canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            paint(&source, bounds, bounds, window, cx);
        },
    )
    .w(px(width))
    .h(px(height))
    .into_any_element()
}

/// Paints the current frame of `source` into `bounds` (snapped to physical
/// pixels) and keeps its player alive. Returns whether a frame was painted.
pub(crate) fn paint(
    source: &Source,
    bounds: Bounds<Pixels>,
    clip: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let scale = window.scale_factor().clamp(1.0, 4.0);
    let phys_w = (f32::from(bounds.size.width) * scale).round().max(1.) as u32;
    let phys_h = (f32::from(bounds.size.height) * scale).round().max(1.) as u32;
    let key = (source.doc_id, phys_w, phys_h, source.tint, source.playback);
    let Some((image, retired)) = current_frame(key, source.kind, &source.path, cx) else {
        return false;
    };
    for old in retired {
        let _ = window.drop_image(old);
    }
    let x = (f32::from(bounds.origin.x) * scale).round() / scale;
    let y = (f32::from(bounds.origin.y) * scale).round() / scale;
    let draw = Bounds::new(
        point(px(x), px(y)),
        size(px(phys_w as f32 / scale), px(phys_h as f32 / scale)),
    );
    let _ = window.paint_image(clip, draw, Corners::default(), image, 0, false);
    true
}

fn current_frame(
    key: Key,
    kind: Kind,
    path: &std::path::Path,
    cx: &mut App,
) -> Option<(Arc<RenderImage>, Vec<Arc<RenderImage>>)> {
    let mut registry = players().lock().ok()?;
    let notifier = match &registry.notifier {
        Some(notifier) => notifier.clone(),
        None => {
            let (tx, rx) = async_channel::bounded::<()>(1);
            cx.spawn(async move |cx| {
                while rx.recv().await.is_ok() {
                    cx.update(|cx| cx.refresh_windows());
                }
            })
            .detach();
            registry.notifier = Some(tx.clone());
            tx
        }
    };
    if !registry.players.contains_key(&key) {
        registry.generation += 1;
        let generation = registry.generation;
        let latest = Arc::new(Mutex::new(None));
        let seen = Arc::new(AtomicU64::new(now_ms()));
        registry.players.insert(
            key,
            Player {
                latest: Arc::clone(&latest),
                shown: None,
                retired: VecDeque::new(),
                seen: Arc::clone(&seen),
                generation,
            },
        );
        let path = path.to_path_buf();
        let spawned = std::thread::Builder::new()
            .name("phoenixgram-animation".into())
            .spawn(move || {
                let output = Output {
                    latest,
                    seen,
                    notifier,
                    width: key.1,
                    height: key.2,
                    tint: key.3,
                    playback: key.4,
                };
                match kind {
                    Kind::Lottie => play_lottie(&path, &output),
                    Kind::Mp4 | Kind::WebM => video::play(&path, &output),
                    Kind::Image => play_image(&path, &output),
                }
                if let Ok(mut registry) = players().lock()
                    && registry
                        .players
                        .get(&key)
                        .is_some_and(|p| p.generation == generation)
                {
                    registry.players.remove(&key);
                }
            });
        if spawned.is_err() {
            registry.players.remove(&key);
            return None;
        }
    }
    let player = registry.players.get_mut(&key)?;
    player.seen.store(now_ms(), Ordering::Relaxed);
    let latest = player.latest.lock().ok()?.clone()?;
    let mut retired = Vec::new();
    if player
        .shown
        .as_ref()
        .is_none_or(|shown| !Arc::ptr_eq(shown, &latest))
    {
        if let Some(previous) = player.shown.replace(Arc::clone(&latest)) {
            player.retired.push_back(previous);
        }
        while player.retired.len() > RETIRED_KEEP {
            retired.extend(player.retired.pop_front());
        }
    }
    registry.with_frames.insert(key.0);
    Some((latest, retired))
}

struct Output {
    latest: Arc<Mutex<Option<Arc<RenderImage>>>>,
    seen: Arc<AtomicU64>,
    notifier: async_channel::Sender<()>,
    width: u32,
    height: u32,
    tint: Option<u32>,
    playback: Playback,
}

impl Output {
    fn alive(&self) -> bool {
        now_ms().saturating_sub(self.seen.load(Ordering::Relaxed)) < IDLE_STOP.as_millis() as u64
    }

    /// Publishes a BGRA frame and asks GPUI to repaint.
    fn publish(&self, mut bgra: image::RgbaImage) {
        if let Some(tint) = self.tint {
            // Images::Colored: the color with the frame's alpha.
            let [_, r, g, b] = tint.to_be_bytes();
            for pixel in bgra.as_chunks_mut::<4>().0 {
                pixel[0] = b;
                pixel[1] = g;
                pixel[2] = r;
            }
        }
        let image = Arc::new(RenderImage::new([image::Frame::new(bgra)]));
        if let Ok(mut latest) = self.latest.lock() {
            *latest = Some(image);
        }
        let _ = self.notifier.try_send(());
    }
}

/// Plays a TGS sticker in a loop at its frame rate (rlottie's `SinglePlayer`),
/// skipping frames when rendering falls behind.
fn play_lottie(path: &std::path::Path, output: &Output) {
    let Some(animation) = std::fs::read(path)
        .ok()
        .and_then(|bytes| crate::lottie::Animation::from_bytes(&bytes))
    else {
        return;
    };
    let frames = animation.frame_count().max(1);
    let frame_time = Duration::from_secs_f32(1. / animation.frame_rate.min(60.));
    let start = Instant::now();
    let mut last = usize::MAX;
    while output.alive() {
        let elapsed = start.elapsed().as_secs_f32();
        let position = (elapsed * animation.frame_rate) as usize;
        let resting = match output.playback {
            Playback::Loop => false,
            Playback::Still => true,
            Playback::Loops(limit) => position / frames >= usize::from(limit),
        };
        let index = if resting { 0 } else { position % frames };
        if index != last {
            last = index;
            let Some(pixmap) = animation.render(index, output.width, output.height) else {
                return;
            };
            let mut rgba = pixmap.take_demultiplied();
            for pixel in rgba.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
            let Some(image) = image::RgbaImage::from_raw(output.width, output.height, rgba) else {
                return;
            };
            output.publish(image);
        }
        std::thread::sleep(if resting { REST_POLL } else { frame_time });
    }
}

/// Decodes a static custom emoji once and keeps it while it stays visible.
fn play_image(path: &std::path::Path, output: &Output) {
    // Static custom emoji may be WebP or PNG; the cache name does not tell.
    let Some(decoded) = image::ImageReader::open(path)
        .and_then(|reader| reader.with_guessed_format())
        .ok()
        .and_then(|reader| reader.decode().ok())
    else {
        return;
    };
    let mut rgba = decoded
        .resize_exact(
            output.width,
            output.height,
            image::imageops::FilterType::Lanczos3,
        )
        .into_rgba8();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    output.publish(rgba);
    while output.alive() {
        std::thread::sleep(REST_POLL);
    }
}

#[cfg(windows)]
mod video {
    use std::{path::Path, time::Instant};

    use image::{RgbaImage, imageops::FilterType};
    use windows::{
        Win32::{
            Media::MediaFoundation::{
                IMFSourceReader, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE,
                MF_MT_SUBTYPE, MF_SOURCE_READER_ALL_STREAMS,
                MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
                MF_SOURCE_READERF_ENDOFSTREAM, MF_VERSION, MFCreateAttributes, MFCreateMediaType,
                MFCreateSourceReaderFromURL, MFMediaType_Video, MFSTARTUP_FULL, MFShutdown,
                MFStartup, MFVideoFormat_RGB32,
            },
            System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
        },
        core::HSTRING,
    };

    use super::{Output, Playback};

    struct Reader {
        reader: IMFSourceReader,
        width: u32,
        height: u32,
        stride: i32,
    }

    fn open(path: &Path) -> windows::core::Result<Reader> {
        // SAFETY: Media Foundation calls on a COM-initialized thread with owned
        // interfaces; the URL outlives the call.
        unsafe {
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 1)?;
            let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
            attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
            let url = HSTRING::from(path.as_os_str());
            let reader = MFCreateSourceReaderFromURL(&url, &attributes)?;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
            reader.SetStreamSelection(video, true)?;
            let wanted = MFCreateMediaType()?;
            wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            wanted.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            reader.SetCurrentMediaType(video, None, &wanted)?;
            let current = reader.GetCurrentMediaType(video)?;
            let frame = current.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let (width, height) = ((frame >> 32) as u32, frame as u32);
            let stride = current
                .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                .map(|stride| stride as i32)
                .unwrap_or((width * 4) as i32);
            Ok(Reader {
                reader,
                width,
                height,
                stride,
            })
        }
    }

    /// Decodes the next frame as BGRA; `None` at the end of the stream.
    fn next_frame(reader: &Reader) -> windows::core::Result<Option<(i64, RgbaImage)>> {
        // SAFETY: the locked buffer is read within its reported length and unlocked
        // before the sample is released.
        unsafe {
            let mut flags = 0u32;
            let mut timestamp = 0i64;
            let mut sample = None;
            reader.reader.ReadSample(
                MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                0,
                None,
                Some(&mut flags),
                Some(&mut timestamp),
                Some(&mut sample),
            )?;
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok(None);
            }
            let Some(sample) = sample else {
                return Ok(Some((timestamp, RgbaImage::new(0, 0))));
            };
            let buffer = sample.ConvertToContiguousBuffer()?;
            let mut data = std::ptr::null_mut();
            let mut length = 0u32;
            buffer.Lock(&mut data, None, Some(&mut length))?;
            let row = (reader.width * 4) as usize;
            let pitch = reader.stride.unsigned_abs() as usize;
            let bytes = std::slice::from_raw_parts(data, length as usize);
            let mut image = RgbaImage::new(reader.width, reader.height);
            for y in 0..reader.height as usize {
                let source_row = if reader.stride < 0 {
                    reader.height as usize - 1 - y
                } else {
                    y
                };
                let start = source_row * pitch;
                let Some(source) = bytes.get(start..start + row) else {
                    break;
                };
                let pixels: &mut [u8] = &mut image;
                let target = &mut pixels[y * row..(y + 1) * row];
                target.copy_from_slice(source);
                for pixel in target.as_chunks_mut::<4>().0 {
                    pixel[3] = 255;
                }
            }
            buffer.Unlock()?;
            Ok(Some((timestamp, image)))
        }
    }

    /// Loops the video without sound at its timestamps, scaled to the output size.
    pub(super) fn play(path: &Path, output: &Output) {
        // SAFETY: balanced COM and Media Foundation initialization on this thread.
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        if unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.is_ok() {
            run(path, output);
            // SAFETY: paired with the successful MFStartup above.
            let _ = unsafe { MFShutdown() };
        }
        if com {
            // SAFETY: paired with the successful CoInitializeEx above.
            unsafe { CoUninitialize() };
        }
    }

    fn run(path: &Path, output: &Output) {
        let mut loops = 0u8;
        while output.alive() {
            let rest = match output.playback {
                Playback::Loop => false,
                Playback::Still => true,
                Playback::Loops(limit) => loops >= limit,
            };
            if rest {
                show_first_frame(path, output);
                while output.alive() {
                    std::thread::sleep(super::REST_POLL);
                }
                return;
            }
            loops = loops.saturating_add(1);
            let Ok(reader) = open(path) else {
                return;
            };
            if reader.width == 0 || reader.height == 0 {
                return;
            }
            let start = Instant::now();
            let mut frames = 0;
            loop {
                if !output.alive() {
                    return;
                }
                let Ok(next) = next_frame(&reader) else {
                    return;
                };
                let Some((timestamp, frame)) = next else {
                    break;
                };
                if frame.width() == 0 {
                    continue;
                }
                frames += 1;
                // Timestamps are in 100 ns units.
                let due = std::time::Duration::from_nanos(timestamp.max(0) as u64 * 100);
                if let Some(wait) = due.checked_sub(start.elapsed()) {
                    std::thread::sleep(wait);
                } else if due + std::time::Duration::from_millis(100) < start.elapsed() {
                    continue;
                }
                output.publish(fit(frame, output));
            }
            if frames == 0 {
                return;
            }
        }
    }

    fn fit(frame: RgbaImage, output: &Output) -> RgbaImage {
        if frame.width() == output.width && frame.height() == output.height {
            frame
        } else {
            image::imageops::resize(&frame, output.width, output.height, FilterType::Triangle)
        }
    }

    fn show_first_frame(path: &Path, output: &Output) {
        let Ok(reader) = open(path) else {
            return;
        };
        while let Ok(Some((_, frame))) = next_frame(&reader) {
            if frame.width() > 0 {
                output.publish(fit(frame, output));
                return;
            }
        }
    }
}

#[cfg(not(windows))]
mod video {
    pub(super) fn play(_path: &std::path::Path, _output: &super::Output) {}
}
