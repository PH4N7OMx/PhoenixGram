use std::time::Duration;

use anyhow::{Context, Result, ensure};
use grammers_client::{
    Client,
    media::{ChatPhoto, Downloadable, Media, Photo, PhotoSize},
    session::storages::MemorySession,
    tl,
};

use super::{dialogs::peer_ref, downloads::fresh_message};
use crate::session::{AvatarKey, MediaThumb, MessagePhoto, PhotoKey, PhotoPurpose, PhotoRequest};

const PREVIEW_BYTES: usize = 512 * 1024;
const PHOTO_BYTES: usize = 16 * 1024 * 1024;
const AVATAR_MAX_BYTES: usize = 2 * 1024 * 1024;

fn dimensions(size: &PhotoSize) -> Option<(i32, i32)> {
    let (width, height) = match size {
        PhotoSize::Size(size) => (size.width, size.height),
        PhotoSize::Cached(size) => (size.width, size.height),
        PhotoSize::Progressive(size) => (size.width, size.height),
        _ => return None,
    };
    ((1..=4096).contains(&width) && (1..=4096).contains(&height)).then_some((width, height))
}

fn full_size(sizes: &[PhotoSize]) -> Option<&PhotoSize> {
    sizes
        .iter()
        .filter(|size| (1..=PHOTO_BYTES).contains(&size.size()))
        .filter_map(|size| {
            let (width, height) = dimensions(size)?;
            let rank = if matches!(size, PhotoSize::Progressive(_)) {
                0
            } else {
                size_rank(size, "ydxcwmbsa") + 1
            };
            Some(((rank, std::cmp::Reverse(width * height)), size))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, size)| size)
}

fn size_rank(size: &PhotoSize, order: &str) -> usize {
    let kind = size.photo_type();
    kind.chars()
        .next()
        .and_then(|kind| order.find(kind))
        .unwrap_or(order.len())
}

fn progressive_preview(size: &PhotoSize) -> Option<usize> {
    let PhotoSize::Progressive(progressive) = size else {
        return None;
    };
    if size.size() <= PREVIEW_BYTES {
        return None;
    }
    let scan = progressive
        .sizes
        .iter()
        .copied()
        .take(progressive.sizes.len().saturating_sub(1))
        .rev()
        .find_map(|bytes| {
            let prefix = usize::try_from(bytes).ok()?;
            (1..=PREVIEW_BYTES).contains(&prefix).then_some(prefix)
        })?;
    Some(scan)
}

fn preview_size(sizes: &[PhotoSize]) -> Option<&PhotoSize> {
    if let Some(full) = full_size(sizes)
        && progressive_preview(full).is_some()
    {
        return Some(full);
    }
    sizes
        .iter()
        .filter(|size| (1..=PREVIEW_BYTES).contains(&size.size()))
        .filter_map(|size| {
            let (width, height) = dimensions(size)?;
            let edge = width.max(height);
            (edge <= 960).then_some(((size_rank(size, "xmbsa"), edge.abs_diff(640)), size))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, size)| size)
        .or_else(|| {
            sizes.iter().find(|size| {
                matches!(size, PhotoSize::Stripped(_)) && (1..=PREVIEW_BYTES).contains(&size.size())
            })
        })
}

pub(super) fn project(media: &tl::types::MessageMediaPhoto) -> Option<Box<MessagePhoto>> {
    if media.ttl_seconds.unwrap_or_default() != 0 {
        return None;
    }
    let photo = Photo { raw: media.clone() };
    let sizes = photo.thumbs();
    let full = full_size(&sizes)?;
    let (width, height) = dimensions(full)?;
    Some(Box::new(MessagePhoto {
        id: photo.id(),
        width,
        height,
        size: full.size() as u64,
        preview: preview_size(&sizes).is_some(),
        spoiler: media.spoiler,
    }))
}

pub(super) struct PhotoFile {
    thumb: PhotoSize,
    dc: Option<i32>,
}

impl Downloadable for PhotoFile {
    fn to_raw_input_location(&self) -> Option<tl::enums::InputFileLocation> {
        self.thumb.to_raw_input_location()
    }

    fn to_data(&self) -> Option<Vec<u8>> {
        self.thumb.to_data()
    }

    fn size(&self) -> Option<usize> {
        Some(self.thumb.size())
    }

    fn dc_id(&self) -> Option<i32> {
        self.dc
    }
}

pub(super) fn photo_file(
    media: Option<Media>,
    id: i64,
    purpose: PhotoPurpose,
) -> Result<PhotoFile> {
    let Some(Media::Photo(photo)) = media else {
        anyhow::bail!("This message no longer contains a photo.");
    };
    ensure!(photo.id() == id, "The photo in this message has changed.");
    ensure!(
        photo.ttl_seconds().unwrap_or_default() == 0,
        "This photo has limited viewing."
    );
    let sizes = photo.thumbs();
    let thumb = if purpose == PhotoPurpose::Preview {
        preview_size(&sizes)
    } else {
        full_size(&sizes)
    }
    .context("The photo size is unavailable.")?
    .clone();
    Ok(PhotoFile {
        thumb,
        dc: photo.dc_id(),
    })
}

pub(super) async fn load(
    client: &Client,
    session: &MemorySession,
    request: PhotoRequest,
) -> Result<Vec<u8>> {
    let PhotoKey { message, id } = request.key;
    let media = fresh_message(
        client,
        session,
        message,
        request.purpose == PhotoPurpose::Copy,
    )
    .await?
    .media();
    let photo = photo_file(media, id, request.purpose)?;
    let expected = photo.size().context("The photo size is unavailable.")?;
    if request.purpose == PhotoPurpose::Preview
        && let Some(prefix) = progressive_preview(&photo.thumb)
    {
        let chunk_size = prefix.next_power_of_two().max(4096) as i32;
        let mut download = client.iter_download(&photo).chunk_size(chunk_size);
        let mut data = tokio::time::timeout(Duration::from_secs(20), download.next())
            .await
            .context("Timed out receiving the photo preview.")??
            .context("The photo preview is unavailable.")?;
        ensure!(
            data.len() >= prefix && data.starts_with(&[0xff, 0xd8]),
            "The JPEG preview is incomplete or invalid."
        );
        data.truncate(prefix);
        if !data.ends_with(&[0xff, 0xd9]) {
            data.extend_from_slice(&[0xff, 0xd9]);
        }
        return Ok(data);
    }
    let mut download = client.iter_download(&photo);
    let mut data = Vec::with_capacity(expected);
    while let Some(chunk) = tokio::time::timeout(Duration::from_secs(20), download.next())
        .await
        .context("Timed out receiving the photo.")??
    {
        ensure!(
            data.len() + chunk.len() <= expected,
            "The photo exceeds its expected size."
        );
        data.extend_from_slice(&chunk);
    }
    ensure!(
        data.len() == expected && data.starts_with(&[0xff, 0xd8]),
        "The JPEG photo is incomplete or invalid."
    );
    Ok(data)
}

pub(super) async fn load_avatar(
    client: &Client,
    session: &MemorySession,
    key: AvatarKey,
) -> Result<Vec<u8>> {
    let reference = peer_ref(session, key.peer).await?;
    let photo = ChatPhoto {
        raw: tl::enums::InputFileLocation::InputPeerPhotoFileLocation(
            tl::types::InputPeerPhotoFileLocation {
                big: true,
                peer: reference.into(),
                photo_id: key.photo_id,
            },
        ),
    };
    let mut download = client.iter_download(&photo);
    let mut data = Vec::new();
    while let Some(chunk) = tokio::time::timeout(Duration::from_secs(12), download.next())
        .await
        .context("Timed out receiving the avatar.")??
    {
        ensure!(
            data.len() + chunk.len() <= AVATAR_MAX_BYTES,
            "The avatar exceeds the size limit."
        );
        data.extend_from_slice(&chunk);
    }
    ensure!(!data.is_empty(), "Telegram returned an empty avatar.");
    Ok(data)
}

pub(super) async fn load_media_thumb(client: &Client, thumb: &MediaThumb) -> Result<Vec<u8>> {
    let location = ChatPhoto {
        raw: tl::enums::InputFileLocation::InputDocumentFileLocation(
            tl::types::InputDocumentFileLocation {
                id: thumb.doc_id,
                access_hash: thumb.access_hash,
                file_reference: thumb.file_reference.clone(),
                thumb_size: thumb.thumb_size.clone(),
            },
        ),
    };
    let mut download = client.iter_download(&location);
    let mut data = Vec::new();
    while let Some(chunk) = tokio::time::timeout(Duration::from_secs(12), download.next())
        .await
        .context("Timed out receiving sticker/GIF preview.")??
    {
        ensure!(
            data.len() + chunk.len() <= AVATAR_MAX_BYTES,
            "The sticker/GIF preview exceeds the size limit."
        );
        data.extend_from_slice(&chunk);
    }
    ensure!(!data.is_empty(), "Telegram returned an empty preview.");
    Ok(data)
}

/// Downloads a whole sticker, animated emoji, or GIF document for inline playback.
pub(super) async fn load_media_file(client: &Client, thumb: &MediaThumb) -> Result<Vec<u8>> {
    let location = ChatPhoto {
        raw: tl::enums::InputFileLocation::InputDocumentFileLocation(
            tl::types::InputDocumentFileLocation {
                id: thumb.doc_id,
                access_hash: thumb.access_hash,
                file_reference: thumb.file_reference.clone(),
                thumb_size: String::new(),
            },
        ),
    };
    let limit = usize::try_from(thumb.size).unwrap_or(0);
    ensure!(
        limit > 0 && limit <= 10 * 1024 * 1024,
        "The animation is too large."
    );
    let mut download = client.iter_download(&location);
    let mut data = Vec::with_capacity(limit);
    while let Some(chunk) = tokio::time::timeout(Duration::from_secs(20), download.next())
        .await
        .context("Timed out receiving the animation.")??
    {
        ensure!(
            data.len() + chunk.len() <= limit,
            "The animation exceeds its size."
        );
        data.extend_from_slice(&chunk);
    }
    ensure!(data.len() == limit, "The animation download is incomplete.");
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnail_selection_keeps_full_resolution_independent() {
        let photo = Photo::from_raw(
            tl::types::Photo {
                has_stickers: false,
                id: 7,
                access_hash: 0,
                file_reference: vec![],
                date: 0,
                sizes: [
                    ("s", 80, 80, 3000),
                    ("m", 320, 240, 24_000),
                    ("y", 1280, 960, 220_000),
                ]
                .into_iter()
                .map(|(kind, w, h, size)| {
                    tl::types::PhotoSize {
                        r#type: kind.into(),
                        w,
                        h,
                        size,
                    }
                    .into()
                })
                .collect(),
                video_sizes: None,
                dc_id: 2,
            }
            .into(),
        );
        let sizes = photo.thumbs();
        assert_eq!(dimensions(preview_size(&sizes).unwrap()), Some((320, 240)));
        assert_eq!(dimensions(full_size(&sizes).unwrap()), Some((1280, 960)));
    }

    #[test]
    fn progressive_photo_picks_highest_scan_within_preview_limit_when_full_is_large() {
        let photo = Photo::from_raw(
            tl::types::Photo {
                has_stickers: false,
                id: 7,
                access_hash: 0,
                file_reference: vec![],
                date: 0,
                sizes: vec![
                    tl::types::PhotoSizeProgressive {
                        r#type: "y".into(),
                        w: 1280,
                        h: 960,
                        sizes: vec![8_000, 24_000, 120_000, 900_000],
                    }
                    .into(),
                ],
                video_sizes: None,
                dc_id: 2,
            }
            .into(),
        );
        let sizes = photo.thumbs();
        assert_eq!(
            progressive_preview(preview_size(&sizes).unwrap()),
            Some(120_000)
        );
        assert_eq!(full_size(&sizes).unwrap().size(), 900_000);
    }
}
