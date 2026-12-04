//! Reads the images rinpdf draws: JPEG, which a PDF holds as it is, and
//! PNG, decoded to pixels.

use std::io::Cursor;

use crate::pdf::ImageFile;

/// The most bytes a decoded image may take: a 4096 × 4096 picture with
/// transparency is 64 MiB.
const MAX_PIXEL_BYTES: usize = 256 << 20;

/// The image in `data`, ready to embed; `None` if it is neither a JPEG nor
/// a PNG rinpdf can read.
pub fn read(data: &[u8]) -> Option<ImageFile> {
    if data.starts_with(&[0xff, 0xd8]) {
        jpeg(data)
    } else if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        png(data)
    } else {
        None
    }
}

/// A JPEG, from its header: its size and color components. Only 8-bit
/// JPEGs, which PDF's DCTDecode filter reads.
fn jpeg(data: &[u8]) -> Option<ImageFile> {
    let be16 = |i: usize| data.get(i..i + 2).map(|b| usize::from(b[0]) << 8 | usize::from(b[1]));
    let mut adobe = false;
    let mut i = 2;
    loop {
        // A segment: 0xff, its marker, its length (which counts itself).
        if data.get(i) != Some(&0xff) {
            return None;
        }
        let marker = *data.get(i + 1)?;
        if marker == 0xff {
            i += 1;
            continue;
        }
        let length = be16(i + 2)?;
        // APP14 "Adobe": CMYK and YCCK are stored inverted.
        adobe |= marker == 0xee && data.get(i + 4..i + 9) == Some(b"Adobe");
        // A start of frame: C0 to CF, but for C4 (Huffman tables), C8 and
        // CC (arithmetic coding).
        if (0xc0..=0xcf).contains(&marker) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            let bits = *data.get(i + 4)?;
            let (height, width) = (be16(i + 5)?, be16(i + 7)?);
            let components = *data.get(i + 9)?;
            let color = match components {
                1 => "/DeviceGray",
                3 => "/DeviceRGB",
                4 => "/DeviceCMYK",
                _ => return None,
            };
            if bits != 8 || width == 0 || height == 0 {
                return None;
            }
            let decode = (components == 4 && adobe).then(|| "[1 0 1 0 1 0 1 0]".to_owned());
            return Some(ImageFile {
                width: width as u32,
                height: height as u32,
                color,
                decode,
                jpeg: true,
                data: data.to_vec(),
                alpha: None,
            });
        }
        i += 2 + length;
    }
}

/// A PNG, decoded to 8-bit gray or RGB, its transparency apart.
fn png(data: &[u8]) -> Option<ImageFile> {
    let mut decoder = png::Decoder::new(Cursor::new(data));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let size = reader.output_buffer_size().filter(|&s| s <= MAX_PIXEL_BYTES)?;
    let mut pixels = vec![0; size];
    let frame = reader.next_frame(&mut pixels).ok()?;
    pixels.truncate(frame.buffer_size());
    let (color, channels, alpha) = match frame.color_type {
        png::ColorType::Grayscale => ("/DeviceGray", 1, false),
        png::ColorType::GrayscaleAlpha => ("/DeviceGray", 1, true),
        png::ColorType::Rgb => ("/DeviceRGB", 3, false),
        png::ColorType::Rgba => ("/DeviceRGB", 3, true),
        // Expanded away by the transformations.
        png::ColorType::Indexed => return None,
    };
    let (pixels, alpha) = if alpha {
        // The color moves down in place, so the decoded pixels, which may
        // be as large as MAX_PIXEL_BYTES, are not held twice.
        let count = pixels.len() / (channels + 1);
        let mut alpha_bytes = Vec::with_capacity(count);
        for i in 0..count {
            let px = i * (channels + 1);
            alpha_bytes.push(pixels[px + channels]);
            pixels.copy_within(px..px + channels, i * channels);
        }
        pixels.truncate(count * channels);
        // The PDF holds every image until it is written: not the
        // transparency's room too.
        pixels.shrink_to_fit();
        // An image opaque throughout needs no mask.
        let opaque = alpha_bytes.iter().all(|&a| a == 255);
        (pixels, (!opaque).then_some(alpha_bytes))
    } else {
        (pixels, None)
    };
    Some(ImageFile { width: frame.width, height: frame.height, color, decode: None, jpeg: false, data: pixels, alpha })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(width: u32, height: u32, color: png::ColorType, pixels: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(color);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header().unwrap().write_image_data(pixels).unwrap();
        out
    }

    #[test]
    fn decodes_a_png_and_parts_its_transparency() {
        let rgba = [255, 0, 0, 255, 0, 255, 0, 128];
        let img = read(&encode(2, 1, png::ColorType::Rgba, &rgba)).unwrap();
        assert_eq!((img.width, img.height, img.color, img.jpeg), (2, 1, "/DeviceRGB", false));
        assert_eq!(img.data, [255, 0, 0, 0, 255, 0]);
        assert_eq!(img.alpha, Some(vec![255, 128]));
    }

    #[test]
    fn parts_the_transparency_of_every_gray_pixel() {
        let img = read(&encode(3, 1, png::ColorType::GrayscaleAlpha, &[1, 10, 2, 20, 3, 30])).unwrap();
        assert_eq!((img.data.as_slice(), img.alpha), (&[1, 2, 3][..], Some(vec![10, 20, 30])));
    }

    #[test]
    fn an_opaque_png_has_no_mask() {
        let img = read(&encode(1, 1, png::ColorType::GrayscaleAlpha, &[7, 255])).unwrap();
        assert_eq!((img.color, img.data.as_slice(), img.alpha), ("/DeviceGray", &[7][..], None));
    }

    #[test]
    fn reads_a_jpeg_header() {
        // SOI, an APP14 Adobe segment, then SOF0: 8 bits, 3 × 2, 4 components.
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xee, 0, 7, b'A', b'd', b'o', b'b', b'e'];
        jpeg.extend([0xff, 0xc0, 0, 17, 8, 0, 3, 0, 2, 4]);
        let img = read(&jpeg).unwrap();
        assert_eq!((img.width, img.height, img.color), (2, 3, "/DeviceCMYK"));
        assert_eq!(img.decode.as_deref(), Some("[1 0 1 0 1 0 1 0]"), "Adobe CMYK is inverted");
        assert!(img.jpeg && img.data == jpeg);
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        assert!(read(b"GIF89a").is_none());
        assert!(read(b"\x89PNG\r\n\x1a\nbroken").is_none());
        assert!(read(&[0xff, 0xd8, 0xff, 0xc0, 0, 17, 12, 0, 1, 0, 1, 1]).is_none(), "12-bit JPEG");
        assert!(read(&[0xff, 0xd8, 0x00]).is_none());
    }
}
