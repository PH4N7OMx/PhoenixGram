use std::{
    collections::{HashMap, VecDeque},
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant, SystemTime},
};

use directories::ProjectDirs;
use gpui_kit::{prelude::FluentBuilder as _, *};
use image::{ImageDecoder as _, ImageReader, imageops::FilterType};

use crate::{
    Phoenixgram,
    session::{Authorization, MediaThumb, Request},
};

const THUMB_RAW_CACHE_LIMIT: usize = 256;
const THUMB_RENDER_CACHE_LIMIT: usize = 256;
const THUMB_DISK_FILE_LIMIT: usize = 400;
const THUMB_CONCURRENCY: usize = 12;
const THUMB_RETRY_DELAY: Duration = Duration::from_secs(30);
const THUMB_MAX_BYTES: u64 = 2 * 1024 * 1024; // Same bound as MTProto load_media_thumb.

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum PickerSection {
    #[default]
    Emoji,
    Stickers,
    Gifs,
}

#[derive(Default)]
pub(crate) struct MediaThumbs {
    raw: HashMap<i64, Result<Arc<[u8]>, Instant>>,
    order: VecDeque<i64>,
    pending: HashMap<i64, ThumbLoad>,
    pub recent_stickers: Vec<MediaThumb>,
    pub stickers_loaded: bool,
    pub saved_gifs: Vec<MediaThumb>,
    pub gifs_loaded: bool,
    pub picker_section: PickerSection,
    /// Sticker and GIF previews that just loaded fade in once.
    fresh: crate::anim::Fresh<i64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ThumbRenderKey {
    doc_id: i64,
    phys_w: u32,
    phys_h: u32,
}

enum ThumbLoad {
    // A new token also distinguishes a re-request after clearing the cache or signing out.
    Preparing(Arc<()>),
    Downloading(ThumbRenderKey),
}

enum ThumbSource {
    Disk(MediaThumb),
    Download(Vec<u8>),
}

#[derive(Default)]
struct ThumbRenderCache {
    entries: HashMap<ThumbRenderKey, Arc<RenderImage>>,
    order: VecDeque<ThumbRenderKey>,
}

fn thumb_render_cache() -> &'static Mutex<ThumbRenderCache> {
    static CACHE: OnceLock<Mutex<ThumbRenderCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(ThumbRenderCache::default()))
}

fn sticker_cache_dir() -> Option<PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        let test_dc = std::env::var("PHOENIXGRAM_TEST_API").as_deref() == Ok("1");
        let dirs = ProjectDirs::from("", "", "Phoenixgram")?;
        let dir = dirs
            .data_local_dir()
            .join("mtproto")
            .join(if test_dc { "test" } else { "production" })
            .join("cache")
            .join("stickers");
        let _ = std::fs::create_dir_all(&dir);
        Some(dir)
    })
    .clone()
}

fn disk_path(dir: &Path, doc_id: i64) -> PathBuf {
    dir.join(format!("{doc_id}.bin"))
}

fn read_disk_thumb(doc_id: i64) -> Option<Vec<u8>> {
    let dir = sticker_cache_dir()?;
    let file = std::fs::File::open(disk_path(&dir, doc_id)).ok()?;
    let mut bytes = Vec::new();
    file.take(THUMB_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= THUMB_MAX_BYTES).then_some(bytes)
}

fn write_disk_thumb(dir: &Path, doc_id: i64, bytes: &[u8]) {
    let _ = std::fs::create_dir_all(dir);
    let target = disk_path(dir, doc_id);
    let tmp = dir.join(format!("{doc_id}.tmp"));
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(&tmp, &target);
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        let mut files: Vec<(SystemTime, PathBuf)> = entries
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                if path.extension().and_then(|s| s.to_str()) != Some("bin") {
                    return None;
                }
                let modified = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                Some((modified, path))
            })
            .collect();
        if files.len() > THUMB_DISK_FILE_LIMIT {
            files.sort_by_key(|(m, _)| *m);
            let remove_count = files.len() - THUMB_DISK_FILE_LIMIT;
            for (_, path) in files.into_iter().take(remove_count) {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

pub(crate) fn clear_sticker_disk_cache() {
    if let Some(dir) = sticker_cache_dir()
        && let Ok(entries) = std::fs::read_dir(&dir)
    {
        for entry in entries.flatten() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    if let Ok(mut cache) = thumb_render_cache().lock() {
        cache.entries.clear();
        cache.order.clear();
    }
}

pub(crate) fn decode_thumb_exact(bytes: &[u8], max_w: u32, max_h: u32) -> Option<Arc<RenderImage>> {
    let max_w = max_w.clamp(16, 1024);
    let max_h = max_h.clamp(16, 1024);
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    if decoder.total_bytes() > 16 * 1024 * 1024 {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut decoded = image::DynamicImage::from_decoder(decoder).ok()?;
    decoded.apply_orientation(orientation);
    if decoded.width() == 0 || decoded.height() == 0 {
        return None;
    }
    if decoded.width() != max_w || decoded.height() != max_h {
        decoded = decoded.resize(max_w, max_h, FilterType::Lanczos3);
    }
    let mut bgra = decoded.into_rgba8();
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new([image::Frame::new(bgra)])))
}

pub(crate) fn cached_thumb_render(
    doc_id: i64,
    bytes: &[u8],
    phys_w: u32,
    phys_h: u32,
) -> Option<Arc<RenderImage>> {
    let phys_w = phys_w.clamp(16, 1024);
    let phys_h = phys_h.clamp(16, 1024);
    let key = ThumbRenderKey {
        doc_id,
        phys_w,
        phys_h,
    };
    if let Ok(cache) = thumb_render_cache().lock()
        && let Some(img) = cache.entries.get(&key)
    {
        return Some(Arc::clone(img));
    }
    let built = decode_thumb_exact(bytes, phys_w, phys_h)?;
    Some(cache_rendered_thumb(key, built))
}

fn cache_rendered_thumb(key: ThumbRenderKey, built: Arc<RenderImage>) -> Arc<RenderImage> {
    if let Ok(mut cache) = thumb_render_cache().lock() {
        if let Some(existing) = cache.entries.get(&key) {
            return Arc::clone(existing);
        }
        if cache.entries.len() >= THUMB_RENDER_CACHE_LIMIT
            && let Some(old) = cache.order.pop_front()
        {
            cache.entries.remove(&old);
        }
        cache.order.push_back(key);
        cache.entries.insert(key, Arc::clone(&built));
    }
    built
}

impl MediaThumbs {
    fn cached_raw(&self, doc_id: i64) -> Option<Arc<[u8]>> {
        self.raw.get(&doc_id)?.as_ref().ok().cloned()
    }

    fn should_request(&self, doc_id: i64) -> bool {
        !self.pending.contains_key(&doc_id)
            && match self.raw.get(&doc_id) {
                Some(Ok(_)) => false,
                Some(Err(failed)) => failed.elapsed() >= THUMB_RETRY_DELAY,
                None => true,
            }
    }

    fn begin_preparing(&mut self, doc_id: i64) -> Option<Arc<()>> {
        if self.pending.len() >= THUMB_CONCURRENCY || !self.should_request(doc_id) {
            return None;
        }
        let token = Arc::new(());
        self.pending
            .insert(doc_id, ThumbLoad::Preparing(Arc::clone(&token)));
        Some(token)
    }

    fn finish_preparing(&mut self, doc_id: i64, token: &Arc<()>) -> bool {
        if !matches!(self.pending.get(&doc_id), Some(ThumbLoad::Preparing(current)) if Arc::ptr_eq(current, token))
        {
            return false;
        }
        self.pending.remove(&doc_id);
        true
    }

    fn take_download(&mut self, doc_id: i64) -> Option<ThumbRenderKey> {
        let ThumbLoad::Downloading(key) = *self.pending.get(&doc_id)? else {
            return None;
        };
        self.pending.remove(&doc_id);
        Some(key)
    }

    pub(crate) fn clear(&mut self) {
        self.raw.clear();
        self.order.clear();
        self.pending.clear();
    }

    fn record(&mut self, doc_id: i64, bytes: Option<Arc<[u8]>>) {
        if self.raw.contains_key(&doc_id) {
            self.order.retain(|id| *id != doc_id);
        } else if self.raw.len() >= THUMB_RAW_CACHE_LIMIT
            && let Some(old) = self.order.pop_front()
        {
            self.raw.remove(&old);
        }
        self.order.push_back(doc_id);
        if bytes.is_some() {
            self.fresh.mark(doc_id);
        }
        self.raw.insert(doc_id, bytes.ok_or_else(Instant::now));
    }
}

impl Phoenixgram {
    // Like Desktop's FileLoader::loadLocal, prepare the first frame off the UI
    // thread and only publish it after rechecking the active request.
    fn prepare_media_thumb(
        &mut self,
        key: ThumbRenderKey,
        source: ThumbSource,
        cx: &mut Context<Self>,
    ) {
        if self.authorization != Authorization::Ready {
            return;
        }
        let doc_id = key.doc_id;
        let Some(token) = self.media_thumbs.begin_preparing(doc_id) else {
            return;
        };
        let prepare = cx.background_spawn(async move {
            let (bytes, fallback) = match source {
                ThumbSource::Disk(thumb) => (read_disk_thumb(doc_id), Some(thumb)),
                ThumbSource::Download(bytes) => (Some(bytes), None),
            };
            let prepared = bytes.and_then(|bytes| {
                let image = decode_thumb_exact(&bytes, key.phys_w, key.phys_h)?;
                Some((Arc::<[u8]>::from(bytes), image))
            });
            (prepared, fallback)
        });
        cx.spawn(async move |owner, cx| {
            let (prepared, fallback) = prepare.await;
            let _ = owner.update(cx, |app, cx| {
                if !app.media_thumbs.finish_preparing(doc_id, &token)
                    || app.authorization != Authorization::Ready
                {
                    return;
                }
                if let Some((bytes, image)) = prepared {
                    cache_rendered_thumb(key, image);
                    if fallback.is_none() {
                        let disk_bytes = Arc::clone(&bytes);
                        cx.background_spawn(async move {
                            if let Some(dir) = sticker_cache_dir() {
                                write_disk_thumb(&dir, doc_id, &disk_bytes);
                            }
                        })
                        .detach();
                    }
                    app.media_thumbs.record(doc_id, Some(bytes));
                } else if let Some(thumb) = fallback {
                    // A missing, truncated or undecodable file is a cache miss.
                    app.media_thumbs
                        .pending
                        .insert(doc_id, ThumbLoad::Downloading(key));
                    app.send(Request::LoadMediaThumb(thumb));
                    return;
                } else {
                    app.media_thumbs.record(doc_id, None);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn media_thumb_loaded(
        &mut self,
        doc_id: i64,
        bytes: Result<Vec<u8>, ()>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.media_thumbs.take_download(doc_id) else {
            return;
        };
        if self.authorization != Authorization::Ready {
            return;
        }
        match bytes {
            Ok(bytes) => self.prepare_media_thumb(key, ThumbSource::Download(bytes), cx),
            Err(()) => {
                self.media_thumbs.record(doc_id, None);
                cx.notify();
            }
        }
    }

    pub(crate) fn ensure_picker_media_loaded(&mut self) {
        if self.authorization != Authorization::Ready {
            return;
        }
        match self.media_thumbs.picker_section {
            PickerSection::Stickers if !self.media_thumbs.stickers_loaded => {
                self.media_thumbs.stickers_loaded = true;
                self.send(Request::LoadRecentStickers);
            }
            PickerSection::Gifs if !self.media_thumbs.gifs_loaded => {
                self.media_thumbs.gifs_loaded = true;
                self.send(Request::LoadSavedGifs);
            }
            _ => {}
        }
    }

    pub(crate) fn send_sticker_or_gif(&mut self, doc: MediaThumb, cx: &mut Context<Self>) {
        if self.authorization != Authorization::Ready || self.send_pending {
            return;
        }
        let Some(chat) = self.chats.selected() else {
            return;
        };
        let reply_to = self.replies.get(&chat).map(|target| target.id);
        self.send(Request::SendDocumentMedia {
            chat,
            doc,
            reply_to,
        });
        self.send_pending = true;
        self.emoji_picker_open = false;
        cx.notify();
    }

    pub(crate) fn render_media_thumb_box(
        &self,
        thumb: &MediaThumb,
        max_w: f32,
        max_h: f32,
        owner: WeakEntity<Self>,
    ) -> AnyElement {
        let doc_id = thumb.doc_id;
        let raw_bytes = self.media_thumbs.cached_raw(doc_id);
        let should_request = raw_bytes.is_none() && self.media_thumbs.should_request(doc_id);
        let ratio = (max_w / thumb.width.max(1) as f32).min(max_h / thumb.height.max(1) as f32);
        let draw_w = (thumb.width as f32 * ratio).clamp(36., max_w).round();
        let draw_h = (thumb.height as f32 * ratio).clamp(36., max_h).round();
        let req_thumb = thumb.clone();
        let fallback_emoji = if thumb.emoji.is_empty() {
            if thumb.is_gif {
                "GIF".to_owned()
            } else {
                "✨".to_owned()
            }
        } else {
            thumb.emoji.clone()
        };

        let file_owner = owner.clone();
        let round_video = thumb.round_video;
        let preview = div()
            .w(px(draw_w))
            .h(px(draw_h))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .when(should_request, |el| {
                el.on_children_prepainted(move |bounds, window, cx| {
                    if !bounds
                        .first()
                        .is_some_and(|b| b.intersects(&window.content_mask().bounds))
                    {
                        return;
                    }
                    let owner = owner.clone();
                    let thumb = req_thumb.clone();
                    let scale = window.scale_factor().clamp(1.0, 4.0);
                    let key = ThumbRenderKey {
                        doc_id,
                        phys_w: ((draw_w * scale).round() as u32).clamp(16, 1024),
                        phys_h: ((draw_h * scale).round() as u32).clamp(16, 1024),
                    };
                    window.defer(cx, move |_, cx| {
                        let _ = owner.update(cx, |app, cx| {
                            app.prepare_media_thumb(key, ThumbSource::Disk(thumb), cx);
                        });
                    });
                })
            })
            .child(if let Some(bytes) = raw_bytes {
                let fresh = self.media_thumbs.fresh.since(&doc_id);
                let art = canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        let scale = window.scale_factor().clamp(1.0, 4.0);
                        let phys_w =
                            (f32::from(bounds.size.width) * scale).round().max(16.0) as u32;
                        let phys_h =
                            (f32::from(bounds.size.height) * scale).round().max(16.0) as u32;
                        let Some(image) = cached_thumb_render(doc_id, &bytes, phys_w, phys_h)
                        else {
                            return;
                        };
                        let img_size = image.size(0);
                        let lw = img_size.width.0 as f32 / scale;
                        let lh = img_size.height.0 as f32 / scale;
                        let ox =
                            f32::from(bounds.origin.x) + (f32::from(bounds.size.width) - lw) * 0.5;
                        let oy =
                            f32::from(bounds.origin.y) + (f32::from(bounds.size.height) - lh) * 0.5;
                        let draw = Bounds::new(
                            point(
                                px((ox * scale).round() / scale),
                                px((oy * scale).round() / scale),
                            ),
                            size(px(lw), px(lh)),
                        );
                        let corners = if round_video {
                            Corners::all(px(lw.min(lh) / 2.))
                        } else {
                            Corners::default()
                        };
                        let _ = window.paint_image(draw, draw, corners, image, 0, false);
                    },
                )
                .size_full()
                .into_any_element();
                crate::anim::appear(
                    art,
                    ("media-thumb-appear", doc_id as u64),
                    fresh,
                    0.,
                    crate::anim::APPEAR_MS,
                    crate::anim::reduce_motion(),
                )
            } else {
                div()
                    .text_size(px(if draw_h > 90. { 44. } else { 24. }))
                    .text_color(crate::theme::window_subtext())
                    .child(fallback_emoji)
                    .into_any_element()
            });
        // Telegram Desktop autoplays animated stickers and GIFs in chats
        // (`PowerSaving::kStickersChat`, Data and Storage autoplay for GIFs).
        let autoplay = if thumb.is_gif {
            self.autoplay_gifs
        } else {
            self.autoplay_stickers
        };
        let Some(kind) = crate::media_player::kind(thumb).filter(|_| autoplay) else {
            return preview.into_any_element();
        };
        let Some(path) = self.media_files.ready(doc_id).cloned() else {
            let file_thumb = thumb.clone();
            let owner = file_owner;
            return div()
                .flex_shrink_0()
                .child(preview)
                .on_children_prepainted(move |bounds, window, cx| {
                    if !bounds
                        .first()
                        .is_some_and(|b| b.intersects(&window.content_mask().bounds))
                    {
                        return;
                    }
                    let owner = owner.clone();
                    let thumb = file_thumb.clone();
                    window.defer(cx, move |_, cx| {
                        let _ = owner.update(cx, |app, cx| app.request_media_file(thumb, cx));
                    });
                })
                .into_any_element();
        };
        let player = crate::media_player::element(doc_id, kind, path, draw_w, draw_h);
        div()
            .relative()
            .flex_shrink_0()
            .w(px(draw_w))
            .h(px(draw_h))
            .when(!crate::media_player::has_frame(doc_id), |el| {
                el.child(preview)
            })
            .child(div().absolute().inset_0().child(player))
            .into_any_element()
    }

    /// Fetches the whole animation file once it scrolls into view.
    pub(crate) fn request_media_file(&mut self, thumb: MediaThumb, cx: &mut Context<Self>) {
        if self.authorization != Authorization::Ready {
            return;
        }
        let Some(kind) = crate::media_player::kind(&thumb) else {
            return;
        };
        if self.media_files.should_request(&thumb, kind) {
            self.send(Request::LoadMediaFile(thumb));
        } else if self.media_files.ready(thumb.doc_id).is_some() {
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::Arc, time::Instant};

    use super::{MediaThumbs, THUMB_CONCURRENCY, THUMB_RETRY_DELAY, decode_thumb_exact};

    #[test]
    fn thumbnail_lookup_is_bounded_and_rejects_stale_completions() {
        let mut thumbs = MediaThumbs::default();
        let stale = thumbs.begin_preparing(0).unwrap();
        assert!(thumbs.begin_preparing(0).is_none());
        for id in 1..THUMB_CONCURRENCY as i64 {
            assert!(thumbs.begin_preparing(id).is_some());
        }
        assert!(thumbs.begin_preparing(100).is_none());
        thumbs.clear();
        let current = thumbs.begin_preparing(0).unwrap();
        assert!(!thumbs.finish_preparing(0, &stale));
        assert!(thumbs.take_download(0).is_none());
        assert!(thumbs.finish_preparing(0, &current));
        assert!(!thumbs.finish_preparing(0, &current));
    }

    #[test]
    fn failed_thumbnail_can_retry_without_duplicating_cache_order() {
        let mut thumbs = MediaThumbs::default();
        thumbs.record(42, None);
        assert!(!thumbs.should_request(42));
        thumbs
            .raw
            .insert(42, Err(Instant::now() - THUMB_RETRY_DELAY));
        assert!(thumbs.should_request(42));
        thumbs.record(42, Some(Arc::from([1_u8])));
        assert_eq!(thumbs.order.len(), 1);
        assert!(!thumbs.should_request(42));
    }

    #[test]
    fn truncated_thumbnail_is_not_a_cache_hit() {
        let png = include_bytes!("../assets/icons/attach.png");
        assert!(decode_thumb_exact(&png[..8], 32, 32).is_none());
        assert!(decode_thumb_exact(png, 32, 32).is_some());
    }
}
