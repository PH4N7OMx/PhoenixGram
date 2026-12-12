use std::{fs::File, io::BufReader, path::Path};

use anyhow::{Context, Result, ensure};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

const INPUT_BYTES: u64 = 50 * 1024 * 1024;
const INPUT_PIXELS: u64 = 40_000_000;
const PHOTO_SIDE: u32 = 1280;
const AVATAR_SIDE: u32 = 640;
const JPEG_QUALITY: u8 = 87;

fn decoder(path: &Path) -> Result<impl ImageDecoder + use<>> {
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file() && metadata.len() <= INPUT_BYTES,
        "The image is too large to prepare as a photo."
    );
    let mut reader = ImageReader::new(BufReader::new(file)).with_guessed_format()?;
    match reader.format() {
        Some(ImageFormat::Jpeg) => {}
        Some(ImageFormat::Png) => {
            let png = image::codecs::png::PngDecoder::new(BufReader::new(File::open(path)?))?;
            ensure!(
                !png.is_apng()?,
                "Animated images must be sent as documents."
            );
        }
        _ => anyhow::bail!("Choose a JPEG or PNG image to send as a photo."),
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(12_000);
    limits.max_image_height = Some(12_000);
    limits.max_alloc = Some(384 * 1024 * 1024);
    reader.limits(limits);
    let decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    ensure!(
        width > 0
            && height > 0
            && u64::from(width) * u64::from(height) <= INPUT_PIXELS
            && u64::from(width.max(height)) <= 20 * u64::from(width.min(height)),
        "The image dimensions are unsupported for a photo."
    );
    Ok(decoder)
}

pub(crate) fn is_supported(path: &Path) -> bool {
    decoder(path).is_ok()
}

fn decode_oriented(path: &Path) -> Result<DynamicImage> {
    let mut decoder = decoder(path).context("Could not open the selected image")?;
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image)
}

fn encode_jpeg(mut image: DynamicImage, max_side: u32) -> Result<Vec<u8>> {
    if image.width().max(image.height()) > max_side {
        image = image.resize(max_side, max_side, image::imageops::FilterType::Lanczos3);
    }
    let opaque = if image.color().has_alpha() {
        let rgba = image.to_rgba8();
        image::RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
            let [r, g, b, a] = rgba.get_pixel(x, y).0;
            let alpha = u16::from(a);
            image::Rgb([r, g, b].map(|channel| {
                ((u16::from(channel) * alpha + 255 * (255 - alpha) + 127) / 255) as u8
            }))
        })
    } else {
        image.into_rgb8()
    };
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY)
        .encode_image(&opaque)?;
    Ok(jpeg)
}

pub(crate) fn prepare(path: &Path) -> Result<Vec<u8>> {
    let image = decode_oriented(path)?;
    encode_jpeg(image, PHOTO_SIDE)
}

pub(crate) fn prepare_avatar(path: &Path) -> Result<Vec<u8>> {
    let mut image = decode_oriented(path)?;
    let (width, height) = (image.width(), image.height());
    let side = width.min(height);
    if width != height {
        image = image.crop_imm((width - side) / 2, (height - side) / 2, side, side);
    }
    encode_jpeg(image, AVATAR_SIDE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transparent_png_is_flattened_and_scaled_to_telegram_photo_limits() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("transparent.png");
        image::RgbaImage::new(1600, 1000).save(&path).unwrap();
        assert!(is_supported(&path));
        let jpeg = prepare(&path).unwrap();
        let image = image::load_from_memory_with_format(&jpeg, ImageFormat::Jpeg)
            .unwrap()
            .to_rgb8();
        assert_eq!(image.dimensions(), (1280, 800));
        assert_eq!(image.get_pixel(10, 10).0, [255, 255, 255]);
    }

    #[test]
    fn avatar_prep_crops_centered_square_within_limit() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("avatar.png");
        image::RgbaImage::new(1600, 1000).save(&path).unwrap();
        let jpeg = prepare_avatar(&path).unwrap();
        let image = image::load_from_memory_with_format(&jpeg, ImageFormat::Jpeg)
            .unwrap()
            .to_rgb8();
        assert_eq!(image.dimensions(), (640, 640));
    }
}
