//! Pictures sent by an administrator as icons. What is stored is drawn again from the pixels:
//! nothing else of the received file is kept, neither its metadata nor anything hidden in it.

use std::io::Cursor;

use image::{
    DynamicImage, ImageDecoder, ImageFormat, Limits,
    codecs::{png::PngDecoder, webp::WebPDecoder},
    imageops::FilterType,
};

pub const MAX_BYTES: usize = 200 * 1024;
pub const MIN_SIDE: u32 = 64;
pub const MAX_SIDE: u32 = 1024;
/// Largest icon of the pages, on a screen with three pixels for one.
const STORED_SIDE: u32 = 256;
/// Difference allowed between the two sides of a square, in percent.
const TOLERANCE: u32 = 2;
/// Memory that a decoder can take: a picture of the largest size, with room to spare.
const MAX_MEMORY: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    TooHeavy,
    /// Neither PNG nor WebP, whatever its name says.
    Format,
    Animated,
    Damaged,
    Side {
        width: u32,
        height: u32,
    },
    NotSquare {
        width: u32,
        height: u32,
    },
}

/// The picture as a new PNG file.
pub fn redraw(bytes: &[u8]) -> Result<Vec<u8>, Refusal> {
    if bytes.len() > MAX_BYTES {
        return Err(Refusal::TooHeavy);
    }
    let picture = match image::guess_format(bytes) {
        Ok(ImageFormat::Png) => {
            let decoder = PngDecoder::with_limits(Cursor::new(bytes), limits()).map_err(damaged)?;
            if decoder.is_apng().map_err(damaged)? {
                return Err(Refusal::Animated);
            }
            decode(decoder)?
        }
        Ok(ImageFormat::WebP) => {
            let decoder = WebPDecoder::new(Cursor::new(bytes)).map_err(damaged)?;
            if decoder.has_animation() {
                return Err(Refusal::Animated);
            }
            decode(decoder)?
        }
        _ => return Err(Refusal::Format),
    };
    let picture = if picture.width().max(picture.height()) > STORED_SIDE {
        picture.resize(STORED_SIDE, STORED_SIDE, FilterType::Lanczos3)
    } else {
        picture
    };
    let mut png = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(picture.into_rgba8())
        .write_to(&mut png, ImageFormat::Png)
        .map_err(damaged)?;
    Ok(png.into_inner())
}

fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_MEMORY);
    limits
}

/// The dimensions are checked before any pixel is read.
fn decode(mut decoder: impl ImageDecoder) -> Result<DynamicImage, Refusal> {
    let (width, height) = decoder.dimensions();
    if width.min(height) < MIN_SIDE || width.max(height) > MAX_SIDE {
        return Err(Refusal::Side { width, height });
    }
    if width.abs_diff(height) * 100 > width.max(height) * TOLERANCE {
        return Err(Refusal::NotSquare { width, height });
    }
    decoder.set_limits(limits()).map_err(damaged)?;
    DynamicImage::from_decoder(decoder).map_err(damaged)
}

fn damaged(error: image::ImageError) -> Refusal {
    tracing::debug!(%error, "picture refused");
    Refusal::Damaged
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
        let mut picture = image::RgbaImage::new(width, height);
        for (x, y, pixel) in picture.enumerate_pixels_mut() {
            *pixel = image::Rgba([(x % 256) as u8, (y % 256) as u8, 90, 255]);
        }
        let mut bytes = Cursor::new(Vec::new());
        picture.write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn png_and_webp_become_a_small_png() {
        for format in [ImageFormat::Png, ImageFormat::WebP] {
            let stored = redraw(&file(300, 300, format)).unwrap();
            let picture = image::load_from_memory_with_format(&stored, ImageFormat::Png).unwrap();
            assert_eq!((picture.width(), picture.height()), (256, 256));
        }
        let small = redraw(&file(64, 64, ImageFormat::Png)).unwrap();
        let picture = image::load_from_memory(&small).unwrap();
        assert_eq!((picture.width(), picture.height()), (64, 64));
    }

    #[test]
    fn the_size_and_the_shape_are_checked() {
        let refused = |width, height| redraw(&file(width, height, ImageFormat::Png)).unwrap_err();
        assert!(redraw(&file(100, 98, ImageFormat::Png)).is_ok());
        assert_eq!(
            refused(100, 97),
            Refusal::NotSquare {
                width: 100,
                height: 97
            }
        );
        assert_eq!(
            refused(63, 63),
            Refusal::Side {
                width: 63,
                height: 63
            }
        );
        assert!(matches!(refused(1025, 1025), Refusal::Side { .. }));
    }

    #[test]
    fn only_the_content_decides() {
        for other in [
            &b"<svg xmlns='http://www.w3.org/2000/svg'/>"[..],
            b"\xff\xd8\xff\xe0 a JPEG",
            b"GIF89a",
            b"",
        ] {
            assert_eq!(redraw(other), Err(Refusal::Format));
        }
        assert_eq!(redraw(&vec![0; MAX_BYTES + 1]), Err(Refusal::TooHeavy));
    }

    #[test]
    fn a_damaged_file_is_refused() {
        let whole = file(80, 80, ImageFormat::Png);
        assert_eq!(redraw(&whole[..whole.len() / 2]), Err(Refusal::Damaged));
        let mut changed = whole.clone();
        let middle = changed.len() / 2;
        changed[middle] ^= 0xff;
        assert_eq!(redraw(&changed), Err(Refusal::Damaged));
        let webp = file(80, 80, ImageFormat::WebP);
        assert_eq!(redraw(&webp[..webp.len() / 2]), Err(Refusal::Damaged));
    }

    #[test]
    fn what_is_hidden_after_the_picture_is_not_kept() {
        let mut bytes = file(80, 80, ImageFormat::Png);
        let clean = redraw(&bytes).unwrap();
        bytes.extend_from_slice(b"<script>alert(1)</script>");
        assert_eq!(redraw(&bytes).unwrap(), clean);
    }
}
