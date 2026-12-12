use std::{
    collections::{HashMap, VecDeque},
    io::{Cursor, Read as _},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::SystemTime,
};

use directories::ProjectDirs;
use gpui_kit::*;
use image::{ImageDecoder as _, ImageFormat, ImageReader, imageops::FilterType};

use crate::{
    Phoenixgram,
    session::{Authorization, AvatarKey, Request},
};

const AVATAR_RAW_CACHE_LIMIT: usize = 512;
const AVATAR_RENDER_CACHE_LIMIT: usize = 512;
const AVATAR_DISK_FILE_LIMIT: usize = 500;
const AVATAR_CONCURRENCY: usize = 16;
const EAGER_PREFETCH_COUNT: usize = 32;
// Match the download limit in mtproto/photos.rs for untrusted disk contents.
const AVATAR_DISK_MAX_BYTES: u64 = 2 * 1024 * 1024;

enum AvatarLoad {
    // A new token per read also distinguishes the same key after a profile reset.
    Disk(Arc<()>),
    Network,
}

#[derive(Default)]
pub(crate) struct Avatars {
    raw: HashMap<AvatarKey, Option<Arc<[u8]>>>,
    order: VecDeque<AvatarKey>,
    pending: HashMap<AvatarKey, AvatarLoad>,
    fresh: crate::anim::Fresh<AvatarKey>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct RenderKey {
    avatar: AvatarKey,
    phys_px: u32,
    circular: bool,
}

#[derive(Default)]
struct AvatarRenderCache {
    entries: HashMap<RenderKey, Arc<RenderImage>>,
    order: VecDeque<RenderKey>,
}

fn render_cache() -> &'static Mutex<AvatarRenderCache> {
    static CACHE: OnceLock<Mutex<AvatarRenderCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(AvatarRenderCache::default()))
}

fn avatar_cache_dir() -> Option<PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        let test_dc = std::env::var("PHOENIXGRAM_TEST_API").as_deref() == Ok("1");
        let dirs = ProjectDirs::from("", "", "Phoenixgram")?;
        let dir = dirs
            .data_local_dir()
            .join("mtproto")
            .join(if test_dc { "test" } else { "production" })
            .join("cache")
            .join("avatars");
        let _ = std::fs::create_dir_all(&dir);
        Some(dir)
    })
    .clone()
}

fn disk_path_in(dir: &Path, key: AvatarKey) -> PathBuf {
    dir.join(format!("{}_{}.jpg", key.peer, key.photo_id))
}

fn read_disk_avatar(dir: &Path, key: AvatarKey) -> Option<Arc<[u8]>> {
    let file = std::fs::File::open(disk_path_in(dir, key)).ok()?;
    let mut bytes = Vec::new();
    file.take(AVATAR_DISK_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > AVATAR_DISK_MAX_BYTES {
        return None;
    }
    // A truncated file can have a valid header. Reject it before hiding the placeholder.
    let mut reader = ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .ok()?;
    if !matches!(
        reader.format(),
        Some(ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP)
    ) {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().ok()?;
    Some(Arc::from(bytes))
}

fn prune_disk_cache(dir: &Path, max_files: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("jpg") {
                return None;
            }
            let modified = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            Some((modified, path))
        })
        .collect();
    if files.len() <= max_files {
        return;
    }
    files.sort_by_key(|(modified, _)| *modified);
    let remove_count = files.len() - max_files;
    for (_, path) in files.into_iter().take(remove_count) {
        let _ = std::fs::remove_file(path);
    }
}

fn write_disk_avatar(dir: &Path, key: AvatarKey, bytes: &[u8]) {
    let _ = std::fs::create_dir_all(dir);
    let target = disk_path_in(dir, key);
    let prefix = format!("{}_", key.peer);
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path != target
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(&prefix) && name.ends_with(".jpg"))
            {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    let tmp = dir.join(format!("{}_{}.tmp", key.peer, key.photo_id));
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(&tmp, &target);
    }
    prune_disk_cache(dir, AVATAR_DISK_FILE_LIMIT);
}

pub(crate) fn disk_cache_stats() -> (usize, u64) {
    let Some(dir) = avatar_cache_dir() else {
        return (0, 0);
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (0, 0);
    };
    let mut count = 0usize;
    let mut total_bytes = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("jpg")
            && let Ok(meta) = entry.metadata()
        {
            count += 1;
            total_bytes = total_bytes.saturating_add(meta.len());
        }
    }
    (count, total_bytes)
}

pub(crate) fn clear_disk_cache() {
    if let Some(dir) = avatar_cache_dir()
        && let Ok(entries) = std::fs::read_dir(&dir)
    {
        for entry in entries.flatten() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    if let Ok(mut cache) = render_cache().lock() {
        cache.entries.clear();
        cache.order.clear();
    }
}

/// Decodes raw JPEG/PNG avatar bytes and resamples with Lanczos3 directly to `phys_px × phys_px`
/// BGRA with optional sub-pixel antialiased circular clipping for 1:1 crisp Windows rendering.
pub(crate) fn decode_avatar_exact(
    bytes: &[u8],
    phys_px: u32,
    circular: bool,
) -> Option<Arc<RenderImage>> {
    let phys_px = phys_px.clamp(16, 1024);
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().ok()?;
    let mut decoded = image::DynamicImage::from_decoder(decoder).ok()?;
    decoded.apply_orientation(orientation);
    let (w, h) = (decoded.width(), decoded.height());
    let side = w.min(h);
    if side == 0 {
        return None;
    }
    if w != h {
        decoded = decoded.crop_imm((w - side) / 2, (h - side) / 2, side, side);
    }
    if decoded.width() != phys_px || decoded.height() != phys_px {
        decoded = decoded.resize_exact(phys_px, phys_px, FilterType::Lanczos3);
    }
    let mut bgra = decoded.into_rgba8();
    let center = (phys_px as f32 - 1.0) * 0.5;
    let radius = phys_px as f32 * 0.5 - 0.5;

    for y in 0..phys_px {
        let dy = y as f32 - center;
        for x in 0..phys_px {
            let pixel = bgra.get_pixel_mut(x, y);
            pixel.0.swap(0, 2); // RGBA -> BGRA
            if circular {
                let dx = x as f32 - center;
                let dist = (dx * dx + dy * dy).sqrt();
                let coverage = (radius - dist + 0.5).clamp(0.0, 1.0);
                pixel.0[3] = ((f32::from(pixel.0[3]) * coverage).round() as u8).min(pixel.0[3]);
            }
        }
    }
    Some(Arc::new(RenderImage::new([image::Frame::new(bgra)])))
}

pub(crate) fn cached_avatar_render(
    key: AvatarKey,
    bytes: &[u8],
    phys_px: u32,
    circular: bool,
) -> Option<Arc<RenderImage>> {
    let phys_px = phys_px.clamp(16, 1024);
    let rkey = RenderKey {
        avatar: key,
        phys_px,
        circular,
    };
    if let Ok(cache) = render_cache().lock()
        && let Some(img) = cache.entries.get(&rkey)
    {
        return Some(Arc::clone(img));
    }
    let built = decode_avatar_exact(bytes, phys_px, circular)?;
    if let Ok(mut cache) = render_cache().lock() {
        if let Some(existing) = cache.entries.get(&rkey) {
            return Some(Arc::clone(existing));
        }
        if cache.entries.len() >= AVATAR_RENDER_CACHE_LIMIT
            && let Some(old) = cache.order.pop_front()
        {
            cache.entries.remove(&old);
        }
        cache.order.push_back(rkey);
        cache.entries.insert(rkey, Arc::clone(&built));
    }
    Some(built)
}

impl Avatars {
    /// Pure in-memory lookup (zero disk I/O during `render()`).
    pub(crate) fn cached_raw(&self, key: AvatarKey) -> Option<Arc<[u8]>> {
        self.raw.get(&key).and_then(Clone::clone)
    }

    pub(crate) fn should_request(&self, key: AvatarKey) -> bool {
        self.pending.len() < AVATAR_CONCURRENCY
            && !self.raw.contains_key(&key)
            && !self.pending.contains_key(&key)
    }

    fn begin_disk_read(&mut self, key: AvatarKey) -> Option<Arc<()>> {
        if !self.should_request(key) {
            return None;
        }
        let ticket = Arc::new(());
        self.pending.insert(key, AvatarLoad::Disk(ticket.clone()));
        Some(ticket)
    }

    fn take_disk_read(&mut self, key: AvatarKey, ticket: &Arc<()>) -> bool {
        if !matches!(self.pending.get(&key), Some(AvatarLoad::Disk(active)) if Arc::ptr_eq(active, ticket))
        {
            return false;
        }
        self.pending.remove(&key);
        true
    }

    pub(crate) fn clear(&mut self) {
        self.raw.clear();
        self.order.clear();
        self.pending.clear();
    }

    fn record(&mut self, key: AvatarKey, bytes: Option<Arc<[u8]>>) {
        if self.raw.len() >= AVATAR_RAW_CACHE_LIMIT
            && let Some(old) = self.order.pop_front()
        {
            self.raw.remove(&old);
        }
        self.order.push_back(key);
        if bytes.is_some() {
            self.fresh.mark(key);
        }
        self.raw.insert(key, bytes);
    }

    /// When the photo for `key` became available, if that was just now.
    pub(crate) fn fresh_since(&self, key: AvatarKey) -> Option<std::time::Instant> {
        self.fresh.since(&key)
    }

    #[cfg(test)]
    fn insert_for_test(&mut self, key: AvatarKey) -> Option<AvatarKey> {
        let evicted = if self.raw.len() == AVATAR_RAW_CACHE_LIMIT {
            let old = self.order.pop_front()?;
            self.raw.remove(&old);
            Some(old)
        } else {
            None
        };
        self.order.push_back(key);
        self.raw.insert(key, None);
        evicted
    }
}

impl Phoenixgram {
    pub(crate) fn avatar_key(&self, peer: i64) -> Option<AvatarKey> {
        let photo_id = self.chats.avatar_photo_id(peer).or_else(|| {
            self.profile
                .data
                .as_ref()
                .filter(|profile| profile.id == peer)
                .and_then(|profile| profile.photo_id)
        })?;
        Some(AvatarKey { peer, photo_id })
    }

    pub(crate) fn request_avatar(&mut self, key: AvatarKey, cx: &mut Context<Self>) {
        if self.authorization != Authorization::Ready {
            return;
        }
        let Some(ticket) = self.avatars.begin_disk_read(key) else {
            return;
        };
        let lookup = cx.background_spawn(async move {
            avatar_cache_dir().and_then(|dir| read_disk_avatar(&dir, key))
        });
        cx.spawn(async move |entity, cx| {
            let cached = lookup.await;
            let _ = entity.update(cx, |app, cx| {
                if !app.avatars.take_disk_read(key, &ticket)
                    || app.authorization != Authorization::Ready
                {
                    return;
                }
                if let Some(bytes) = cached {
                    app.avatars.record(key, Some(bytes));
                    app.prefetch_visible_avatars(cx);
                    cx.notify();
                } else {
                    app.avatars.pending.insert(key, AvatarLoad::Network);
                    app.send(Request::LoadAvatar(key));
                }
            });
        })
        .detach();
    }

    pub(crate) fn clear_local_avatar_cache(&mut self, cx: &mut Context<Self>) {
        clear_disk_cache();
        crate::stickers::clear_sticker_disk_cache();
        self.avatars.clear();
        self.media_thumbs.clear();
        self.prefetch_visible_avatars(cx);
        cx.notify();
    }

    /// Eagerly warms avatars for the top visible dialogs and the user's own profile so they
    /// appear immediately when dialogs load instead of waiting for paint/scroll round-trips.
    pub(crate) fn prefetch_visible_avatars(&mut self, cx: &mut Context<Self>) {
        if self.authorization != Authorization::Ready {
            return;
        }
        let mut keys = Vec::new();
        if let Some(profile) = self.profile.data.as_ref()
            && let Some(photo_id) = profile.photo_id
        {
            keys.push(AvatarKey {
                peer: profile.id,
                photo_id,
            });
        }
        for &id in self.chats.row_ids().iter().take(EAGER_PREFETCH_COUNT) {
            if let Some(key) = self.avatar_key(id) {
                keys.push(key);
            }
        }
        for key in keys {
            self.request_avatar(key, cx);
        }
    }

    pub(crate) fn avatar_loaded(
        &mut self,
        key: AvatarKey,
        bytes: Result<Vec<u8>, ()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.avatars.pending.get(&key), Some(AvatarLoad::Network)) {
            return;
        }
        self.avatars.pending.remove(&key);
        if self.authorization != Authorization::Ready {
            return;
        }
        let Ok(bytes) = bytes else {
            self.avatars.record(key, None);
            self.prefetch_visible_avatars(cx);
            cx.notify();
            return;
        };
        let valid = ImageReader::new(Cursor::new(&bytes))
            .with_guessed_format()
            .ok()
            .and_then(|r| r.format())
            .is_some_and(|fmt| {
                matches!(
                    fmt,
                    ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP
                )
            });
        if !valid {
            self.avatars.record(key, None);
            self.prefetch_visible_avatars(cx);
            cx.notify();
            return;
        }
        let shared: Arc<[u8]> = Arc::from(bytes);
        let disk_bytes = Arc::clone(&shared);
        cx.background_spawn(async move {
            if let Some(dir) = avatar_cache_dir() {
                write_disk_avatar(&dir, key, &disk_bytes);
            }
        })
        .detach();
        self.avatars.record(key, Some(shared));
        self.prefetch_visible_avatars(cx);
        cx.notify();
        window.refresh();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AVATAR_CONCURRENCY, AVATAR_RAW_CACHE_LIMIT, AvatarKey, AvatarLoad, Avatars,
        decode_avatar_exact, disk_path_in, prune_disk_cache, read_disk_avatar, write_disk_avatar,
    };

    #[test]
    fn disk_lookups_share_the_download_budget_and_ignore_stale_completions() {
        let mut cache = Avatars::default();
        let key = AvatarKey {
            peer: 0,
            photo_id: 1,
        };
        let stale = cache.begin_disk_read(key).unwrap();
        assert!(cache.begin_disk_read(key).is_none());
        cache.clear();
        let current = cache.begin_disk_read(key).unwrap();
        assert!(!cache.take_disk_read(key, &stale));
        assert!(cache.take_disk_read(key, &current));
        cache.pending.insert(key, AvatarLoad::Network);
        assert!(!cache.take_disk_read(key, &current));
        assert!(!cache.should_request(key));

        for peer in 1..AVATAR_CONCURRENCY {
            cache
                .begin_disk_read(AvatarKey {
                    peer: peer as i64,
                    ..key
                })
                .unwrap();
        }
        let next = AvatarKey {
            peer: AVATAR_CONCURRENCY as i64,
            ..key
        };
        assert!(cache.begin_disk_read(next).is_none());
        cache.pending.remove(&key);
        assert!(cache.begin_disk_read(next).is_some());
    }

    #[test]
    fn disk_lookups_only_accept_decodable_avatars() {
        let dir = tempfile::tempdir().unwrap();
        let key = AvatarKey {
            peer: 42,
            photo_id: 1,
        };
        assert!(read_disk_avatar(dir.path(), key).is_none());
        let mut png = Vec::new();
        image::DynamicImage::new_rgba8(8, 8)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        write_disk_avatar(dir.path(), key, &png[..png.len() / 2]);
        assert!(read_disk_avatar(dir.path(), key).is_none());
        write_disk_avatar(dir.path(), key, &png);
        assert_eq!(read_disk_avatar(dir.path(), key).unwrap().as_ref(), png);
    }

    #[test]
    fn bounds_avatar_cache_size_and_deduplicates_by_peer_and_photo_id() {
        let mut cache = Avatars::default();
        for i in 0..AVATAR_RAW_CACHE_LIMIT {
            assert!(
                cache
                    .insert_for_test(AvatarKey {
                        peer: i as i64,
                        photo_id: 1,
                    })
                    .is_none()
            );
        }
        assert!(!cache.should_request(AvatarKey {
            peer: 1,
            photo_id: 1,
        }));
        let evicted = cache.insert_for_test(AvatarKey {
            peer: 9999,
            photo_id: 2,
        });
        assert_eq!(
            evicted,
            Some(AvatarKey {
                peer: 0,
                photo_id: 1,
            })
        );
        assert!(cache.should_request(AvatarKey {
            peer: 1,
            photo_id: 2,
        }));
    }

    #[test]
    fn disk_cache_replaces_old_photo_version_and_enforces_file_limit() {
        let dir = tempfile::tempdir().unwrap();
        let old = AvatarKey {
            peer: 42,
            photo_id: 100,
        };
        let new = AvatarKey {
            peer: 42,
            photo_id: 200,
        };
        write_disk_avatar(dir.path(), old, b"old-bytes");
        assert!(disk_path_in(dir.path(), old).exists());
        write_disk_avatar(dir.path(), new, b"new-bytes");
        assert!(!disk_path_in(dir.path(), old).exists());
        assert_eq!(
            std::fs::read(disk_path_in(dir.path(), new)).unwrap(),
            b"new-bytes"
        );

        for peer in 1..=5 {
            write_disk_avatar(dir.path(), AvatarKey { peer, photo_id: 1 }, b"data");
        }
        prune_disk_cache(dir.path(), 3);
        let remaining = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("jpg"))
            .count();
        assert_eq!(remaining, 3);
    }

    #[test]
    fn decodes_circular_avatar_to_exact_physical_pixels() {
        let mut img = image::RgbaImage::new(200, 200);
        for pixel in img.pixels_mut() {
            *pixel = image::Rgba([80, 160, 240, 255]);
        }
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let rendered = decode_avatar_exact(&png, 46, true).expect("avatar decode");
        assert_eq!(rendered.size(0).width.0, 46);
        assert_eq!(rendered.size(0).height.0, 46);
        let bytes = rendered.as_bytes(0).unwrap();
        assert_eq!(bytes[3], 0);
        let center_offset = ((23 * 46 + 23) * 4) as usize;
        assert_eq!(bytes[center_offset + 3], 255);
    }
}
