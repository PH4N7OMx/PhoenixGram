//! Custom (premium) emoji, like Telegram Desktop's `Data::CustomEmojiManager`
//! and `Ui::CustomEmoji::Instance`.
//!
//! Painting a custom emoji registers its document ID. The application drains the
//! registered IDs into `messages.getCustomEmojiDocuments` batches of up to 100,
//! downloads each file into the animation cache, and [`media_player`] plays it.
//! While the file loads, the document's `photoPathSize` outline is painted in the
//! text color at one eighth of its alpha (`PreviewColorFromTextColor`).

use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use gpui_kit::{
    AnyElement, App, Bounds, Corners, Hsla, IntoElement as _, Pixels, RenderImage, Rgba,
    Styled as _, Window, canvas, point, px, size,
};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};

use crate::{
    media_player::{self, Playback, Source},
    session::MediaThumb,
};

/// `kMaxPerRequest` in `data_custom_emoji.cpp`.
pub(crate) const MAX_PER_REQUEST: usize = 100;
/// `kPlayStatusLimit`: emoji statuses play twice, then rest on the first frame.
const STATUS_LOOPS: u8 = 2;
/// Sticker outlines are given in a 512 x 512 box.
const OUTLINE_BOX: f32 = 512.;
const OUTLINE_CACHE_LIMIT: usize = 256;

static AUTOPLAY_CHAT: AtomicBool = AtomicBool::new(true);
static AUTOPLAY_STATUS: AtomicBool = AtomicBool::new(true);

struct Resolved {
    thumb: MediaThumb,
    outline: Option<tiny_skia::Path>,
    file: Option<PathBuf>,
}

enum Entry {
    Wanted,
    Requested,
    Resolved(Box<Resolved>),
    Failed,
}

#[derive(Default)]
struct Store {
    entries: HashMap<i64, Entry>,
    wanted: Vec<i64>,
    notifier: Option<async_channel::Sender<()>>,
    outlines: HashMap<(i64, u32, u32), Arc<RenderImage>>,
    outline_order: VecDeque<(i64, u32, u32)>,
}

fn store() -> &'static Mutex<Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(Store::default()))
}

/// Connects the channel that wakes the application when new IDs are wanted.
pub(crate) fn install_notifier(notifier: async_channel::Sender<()>) {
    if let Ok(mut store) = store().lock() {
        store.notifier = Some(notifier);
    }
}

/// `PowerSaving::kEmojiChat` and `kEmojiStatus` off.
pub(crate) fn set_autoplay(chat: bool, status: bool) {
    AUTOPLAY_CHAT.store(chat, Ordering::Relaxed);
    AUTOPLAY_STATUS.store(status, Ordering::Relaxed);
}

/// Playback for custom emoji inside messages.
pub(crate) fn chat_playback() -> Playback {
    if AUTOPLAY_CHAT.load(Ordering::Relaxed) {
        Playback::Loop
    } else {
        Playback::Still
    }
}

/// Playback for emoji statuses next to names (`LimitedLoopsEmoji`).
pub(crate) fn status_playback() -> Playback {
    if AUTOPLAY_STATUS.load(Ordering::Relaxed) {
        Playback::Loops(STATUS_LOOPS)
    } else {
        Playback::Still
    }
}

/// Takes the next batch of wanted IDs and marks them requested.
pub(crate) fn take_wanted() -> Vec<i64> {
    let Ok(mut store) = store().lock() else {
        return Vec::new();
    };
    let count = store.wanted.len().min(MAX_PER_REQUEST);
    let batch: Vec<i64> = store.wanted.drain(..count).collect();
    for id in &batch {
        store.entries.insert(*id, Entry::Requested);
    }
    batch
}

/// Records a `messages.getCustomEmojiDocuments` result. Returns the resolved
/// documents whose files should be fetched; IDs Telegram did not return fail.
pub(crate) fn resolve(requested: &[i64], result: Result<Vec<MediaThumb>, ()>) -> Vec<MediaThumb> {
    let Ok(mut store) = store().lock() else {
        return Vec::new();
    };
    let documents = result.unwrap_or_default();
    for id in requested {
        if !documents.iter().any(|thumb| thumb.doc_id == *id) {
            store.entries.insert(*id, Entry::Failed);
        }
    }
    for thumb in &documents {
        store.entries.insert(
            thumb.doc_id,
            Entry::Resolved(Box::new(Resolved {
                thumb: thumb.clone(),
                outline: parse_outline(&thumb.outline),
                file: None,
            })),
        );
    }
    documents
}

/// Attaches a downloaded (or cached) file to a resolved custom emoji.
pub(crate) fn file_ready(doc_id: i64, path: PathBuf) {
    if let Ok(mut store) = store().lock()
        && let Some(Entry::Resolved(resolved)) = store.entries.get_mut(&doc_id)
    {
        resolved.file = Some(path);
    }
}

/// Forgets every document, for sign-out and account switches.
pub(crate) fn clear() {
    if let Ok(mut store) = store().lock() {
        store.entries.clear();
        store.wanted.clear();
        store.outlines.clear();
        store.outline_order.clear();
    }
}

fn want(store: &mut Store, doc_id: i64) {
    store.entries.insert(doc_id, Entry::Wanted);
    store.wanted.push(doc_id);
    if let Some(notifier) = &store.notifier {
        let _ = notifier.try_send(());
    }
}

fn rgb(color: Hsla) -> u32 {
    let rgba = Rgba::from(color);
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u32;
    (channel(rgba.r) << 16) | (channel(rgba.g) << 8) | channel(rgba.b)
}

/// Paints the custom emoji `doc_id` into the square `bounds`. `color` is the
/// surrounding text color, used for `text_color` emoji and the loading outline.
/// Returns `false` when the document cannot be shown, so the caller can paint
/// the fallback emoji instead.
pub(crate) fn paint(
    doc_id: i64,
    bounds: Bounds<Pixels>,
    color: Hsla,
    playback: Playback,
    clip: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let (source, outline) = {
        let Ok(mut store) = store().lock() else {
            return false;
        };
        let (thumb, outline, file) = match store.entries.get(&doc_id) {
            None => {
                want(&mut store, doc_id);
                return true;
            }
            Some(Entry::Wanted | Entry::Requested) => return true,
            Some(Entry::Failed) => return false,
            Some(Entry::Resolved(resolved)) => (&resolved.thumb, &resolved.outline, &resolved.file),
        };
        let source = file.as_ref().and_then(|path| {
            Some(Source {
                doc_id,
                kind: media_player::kind(thumb)?,
                path: path.clone(),
                tint: thumb.text_color.then(|| rgb(color)),
                playback,
            })
        });
        let scale = window.scale_factor().clamp(1.0, 4.0);
        let phys = (f32::from(bounds.size.width) * scale).round().max(1.) as u32;
        let alpha = Rgba::from(color).a;
        let preview = ((alpha * 255.).round() as u32 + 1) / 8;
        let key = (doc_id, phys, (rgb(color) << 8) | preview.min(255));
        let cached = store.outlines.get(&key).cloned();
        let outline = match cached {
            Some(image) => Some(image),
            None => outline
                .as_ref()
                .and_then(|path| render_outline(path, phys, key.2))
                .inspect(|image| {
                    if store.outlines.len() >= OUTLINE_CACHE_LIMIT
                        && let Some(old) = store.outline_order.pop_front()
                    {
                        store.outlines.remove(&old);
                    }
                    store.outline_order.push_back(key);
                    store.outlines.insert(key, Arc::clone(image));
                }),
        };
        (source, outline)
    };
    if let Some(source) = source
        && media_player::paint(&source, bounds, clip, window, cx)
    {
        return true;
    }
    if let Some(image) = outline {
        let scale = window.scale_factor().clamp(1.0, 4.0);
        let x = (f32::from(bounds.origin.x) * scale).round() / scale;
        let y = (f32::from(bounds.origin.y) * scale).round() / scale;
        let side = image.size(0).width.0 as f32 / scale;
        let draw = Bounds::new(point(px(x), px(y)), size(px(side), px(side)));
        let _ = window.paint_image(clip, draw, Corners::default(), image, 0, false);
    }
    true
}

/// A square element showing one custom emoji at `side` logical pixels.
pub(crate) fn element(doc_id: i64, side: f32, color: Hsla, playback: Playback) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            paint(doc_id, bounds, color, playback, bounds, window, cx);
        },
    )
    .flex_shrink_0()
    .size(px(side))
    .into_any_element()
}

/// `0xRRGGBBAA` outline fill rendered at `phys` square pixels as BGRA.
fn render_outline(path: &tiny_skia::Path, phys: u32, rgba: u32) -> Option<Arc<RenderImage>> {
    let mut pixmap = Pixmap::new(phys, phys)?;
    let [r, g, b, a] = rgba.to_be_bytes();
    let mut paint = Paint::default();
    paint.set_color_rgba8(r, g, b, a);
    paint.anti_alias = true;
    let scale = phys as f32 / OUTLINE_BOX;
    pixmap.fill_path(
        path,
        &paint,
        FillRule::Winding,
        Transform::from_scale(scale, scale),
        None,
    );
    let mut data = pixmap.take_demultiplied();
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let frame = image::RgbaImage::from_raw(phys, phys, data)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(frame)])))
}

/// `Images::ExpandPathInlineBytes` (from TDLib).
fn expand_outline(bytes: &[u8]) -> String {
    const LOOKUP: &[u8] = b"AACAAAAHAAALMAAAQASTAVAAAZaacaaaahaaalmaaaqastava.az0123456789-,";
    let mut result = String::with_capacity(3 * (bytes.len() + 1));
    result.push('M');
    for &c in bytes {
        if c >= 128 + 64 {
            result.push(char::from(LOOKUP[usize::from(c - 128 - 64)]));
        } else {
            if c >= 128 {
                result.push(',');
            } else if c >= 64 {
                result.push('-');
            }
            result.push_str(&(c & 63).to_string());
        }
    }
    result.push('z');
    result
}

/// `Images::PathFromInlineBytes`: the SVG subset (M, L, H, V, C, S, Z and their
/// relative forms) Telegram uses for sticker outlines.
fn parse_outline(bytes: &[u8]) -> Option<tiny_skia::Path> {
    if bytes.is_empty() {
        return None;
    }
    let expanded = expand_outline(bytes);
    let path = expanded.as_bytes();
    let at = |position: usize| path.get(position).copied().unwrap_or(0);
    let mut position = 0usize;
    let skip_commas = |position: &mut usize| {
        while at(*position) == b',' {
            *position += 1;
        }
    };
    let number = |position: &mut usize| -> f32 {
        skip_commas(position);
        let mut sign = 1.;
        if at(*position) == b'-' {
            sign = -1.;
            *position += 1;
        }
        let mut result = 0f64;
        while at(*position).is_ascii_digit() {
            result = result * 10. + f64::from(at(*position) - b'0');
            *position += 1;
        }
        if at(*position) == b'.' {
            *position += 1;
            let mut multiplier = 0.1;
            while at(*position).is_ascii_digit() {
                result += f64::from(at(*position) - b'0') * multiplier;
                multiplier *= 0.1;
                *position += 1;
            }
        }
        sign * result as f32
    };
    let mut builder = PathBuilder::new();
    let (mut x, mut y) = (0f32, 0f32);
    while at(position) != 0 {
        skip_commas(&mut position);
        if at(position) == 0 {
            break;
        }
        while matches!(at(position), b'm' | b'M') {
            let command = at(position);
            position += 1;
            loop {
                if command == b'm' {
                    x += number(&mut position);
                    y += number(&mut position);
                } else {
                    x = number(&mut position);
                    y = number(&mut position);
                }
                skip_commas(&mut position);
                if at(position) == 0 || at(position).is_ascii_alphabetic() {
                    break;
                }
            }
        }
        let (start_x, start_y) = (x, y);
        builder.move_to(start_x, start_y);
        let mut last_control: Option<(f32, f32)> = None;
        let mut command = b'-';
        loop {
            skip_commas(&mut position);
            if at(position) == 0 {
                return None;
            }
            if at(position).is_ascii_alphabetic() {
                command = at(position);
                position += 1;
            }
            match command {
                b'l' | b'L' | b'h' | b'H' | b'v' | b'V' => {
                    if matches!(command, b'l' | b'h') {
                        x += number(&mut position);
                    } else if matches!(command, b'L' | b'H') {
                        x = number(&mut position);
                    }
                    if matches!(command, b'l' | b'v') {
                        y += number(&mut position);
                    } else if matches!(command, b'L' | b'V') {
                        y = number(&mut position);
                    }
                    builder.line_to(x, y);
                    last_control = None;
                }
                b'C' | b'c' | b'S' | b's' => {
                    let (start_control_x, start_control_y) = if matches!(command, b'S' | b's') {
                        last_control.map_or((x, y), |(cx, cy)| (2. * x - cx, 2. * y - cy))
                    } else {
                        let mut control = (number(&mut position), number(&mut position));
                        if command == b'c' {
                            control.0 += x;
                            control.1 += y;
                        }
                        control
                    };
                    let mut end_control = (number(&mut position), number(&mut position));
                    if matches!(command, b'c' | b's') {
                        end_control.0 += x;
                        end_control.1 += y;
                    }
                    last_control = Some(end_control);
                    if matches!(command, b'c' | b's') {
                        x += number(&mut position);
                        y += number(&mut position);
                    } else {
                        x = number(&mut position);
                        y = number(&mut position);
                    }
                    builder.cubic_to(
                        start_control_x,
                        start_control_y,
                        end_control.0,
                        end_control.1,
                        x,
                        y,
                    );
                }
                b'm' | b'M' | b'z' | b'Z' => {
                    if matches!(command, b'm' | b'M') {
                        position -= 1;
                    }
                    if x != start_x || y != start_y {
                        x = start_x;
                        y = start_y;
                        builder.line_to(x, y);
                    }
                    builder.close();
                    break;
                }
                _ => return None,
            }
        }
    }
    builder.finish()
}

#[cfg(test)]
mod tests {
    use super::{expand_outline, parse_outline};

    #[test]
    fn outline_bytes_expand_like_tdlib() {
        // 0xC0 + 0 is 'A', 5 stays a number, 0x80 | 3 is ",3", 0x40 | 2 is "-2".
        assert_eq!(expand_outline(&[0xC0, 5, 0x83, 0x42]), "MA5,3-2z");
        assert_eq!(expand_outline(&[]), "Mz");
    }

    #[test]
    fn outline_parses_lines_curves_and_closes() {
        // "M10,10L36,10L36,40c-10,0-20,0-26-30z"
        let mut bytes = vec![10, 0x80 | 10];
        bytes.extend([0xC0 + 11, 36, 0x80 | 10]);
        bytes.extend([0xC0 + 11, 36, 0x80 | 40]);
        bytes.extend([
            0xC0 + 28,
            0x40 | 10,
            0x80,
            0x40 | 20,
            0x80,
            0x40 | 26,
            0x40 | 30,
        ]);
        let path = parse_outline(&bytes).expect("path");
        let bounds = path.bounds();
        assert_eq!(bounds.left(), 10.);
        assert_eq!(bounds.top(), 10.);
        assert_eq!(bounds.right(), 36.);
        assert_eq!(bounds.bottom(), 40.);
        assert!(parse_outline(&[]).is_none());
    }
}
