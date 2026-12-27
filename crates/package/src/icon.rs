//! The icon of the application, in the format of every system, made from the
//! one picture of the project.

use std::io::Cursor;

use image::{imageops, ImageFormat, ImageReader, Limits, Rgba, Rgba32FImage, RgbaImage};

use crate::error::BuildError;

/// The largest side that any system uses.
const LARGEST: u32 = 1024;
/// A smaller picture is scaled up to this, so every system finds something.
const SMALLEST: u32 = 256;
const LINUX: [u32; 6] = [16, 32, 48, 128, 256, 512];
const WINDOWS: [u32; 7] = [16, 20, 24, 32, 48, 64, 256];
/// The entries of an `.icns` that hold a PNG, by type and side. The 16-point
/// icon is there in double size only (`ic11`), because readers disagree about a
/// PNG in the types for the single size.
const MACOS: [(&[u8; 4], u32); 8] = [
    (b"ic11", 32),
    (b"ic12", 64),
    (b"ic07", 128),
    (b"ic13", 256),
    (b"ic08", 256),
    (b"ic14", 512),
    (b"ic09", 512),
    (b"ic10", 1024),
];

/// A square picture of at least [`SMALLEST`] and at most [`LARGEST`].
pub struct Icon {
    picture: RgbaImage,
    /// Something the user may want to improve.
    pub note: Option<String>,
}

impl Icon {
    /// The icon out of a PNG or JPEG. A picture that is not square is put on a
    /// transparent square and not stretched.
    pub fn read(bytes: &[u8]) -> Result<Self, BuildError> {
        let unusable = || {
            BuildError::Icon(
                "The picture for the icon cannot be used. Choose a PNG picture, best 1024 by \
                 1024 pixels."
                    .into(),
            )
        };
        let mut reader = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|_| unusable())?;
        // A small file can claim to be an enormous picture.
        let mut limits = Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        reader.limits(limits);
        let picture = reader.decode().map_err(|_| unusable())?.into_rgba8();
        let (width, height) = picture.dimensions();
        let side = width.max(height);
        if side == 0 {
            return Err(unusable());
        }

        let mut notes = Vec::new();
        if width != height {
            notes.push("is not square, so it gets an empty border".to_string());
        }
        if side < 512 {
            notes.push(format!("is only {side} pixels large and will look blurred"));
        }
        let note = (!notes.is_empty()).then(|| {
            format!(
                "The picture for the icon {}. Best is a square picture of 1024 by 1024 pixels.",
                notes.join(" and ")
            )
        });

        let picture = if width == height {
            picture
        } else {
            let mut square = RgbaImage::new(side, side);
            let (x, y) = ((side - width) / 2, (side - height) / 2);
            imageops::replace(&mut square, &picture, x.into(), y.into());
            square
        };
        Ok(Self {
            picture: scaled(&picture, side.clamp(SMALLEST, LARGEST)),
            note,
        })
    }

    /// For a project without an icon: a window on a tile in the colour of the
    /// application (`0xRRGGBB`).
    pub fn standard(color: u32) -> Self {
        let channel = |shift: u32| ((color >> shift) & 0xFF) as f32 / 255.0;
        let tile = [channel(16), channel(8), channel(0)];
        let light = 0.299 * tile[0] + 0.587 * tile[1] + 0.114 * tile[2] > 0.65;
        let ink = if light { [0.1, 0.1, 0.12] } else { [1.0; 3] };
        // How much of the pixel is inside a box with round corners.
        let inside = |x: f32, y: f32, center: (f32, f32), half: (f32, f32), radius: f32| {
            let dx = (x - center.0).abs() - half.0 + radius;
            let dy = (y - center.1).abs() - half.1 + radius;
            let outside = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
            (0.5 - outside).clamp(0.0, 1.0)
        };
        let picture = RgbaImage::from_fn(LARGEST, LARGEST, |x, y| {
            let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
            let alpha = inside(x, y, (512.0, 512.0), (412.0, 412.0), 185.0);
            let frame = inside(x, y, (512.0, 512.0), (250.0, 200.0), 48.0);
            let page = inside(x, y, (512.0, 552.0), (210.0, 120.0), 14.0);
            let line = inside(x, y, (450.0, 512.0), (100.0, 20.0), 20.0);
            let button = inside(x, y, (420.0, 602.0), (70.0, 30.0), 30.0);
            let drawn = (frame - page).max(line).max(button).clamp(0.0, 1.0);
            let mix = |i: usize| ((tile[i] + (ink[i] - tile[i]) * drawn) * 255.0).round() as u8;
            Rgba([mix(0), mix(1), mix(2), (alpha * 255.0).round() as u8])
        });
        Self {
            picture,
            note: None,
        }
    }

    fn png(&self, side: u32) -> Vec<u8> {
        encode_png(&scaled(&self.picture, side))
    }

    /// The PNGs for the icon folders of Linux, by side.
    pub fn linux(&self) -> Vec<(u32, Vec<u8>)> {
        LINUX
            .into_iter()
            .filter(|side| *side <= self.picture.width())
            .map(|side| (side, self.png(side)))
            .collect()
    }

    /// The `.icns` for macOS. Sizes the picture does not have are left out; the
    /// system scales the largest one itself.
    pub fn icns(&self) -> Vec<u8> {
        let mut body = Vec::new();
        for (kind, side) in MACOS {
            if side > self.picture.width() {
                continue;
            }
            let png = self.png(side);
            body.extend_from_slice(kind);
            body.extend_from_slice(&(8 + png.len() as u32).to_be_bytes());
            body.extend_from_slice(&png);
        }
        let mut out = b"icns".to_vec();
        out.extend_from_slice(&(8 + body.len() as u32).to_be_bytes());
        out.extend(body);
        out
    }

    /// The pictures for the resources of a Windows program, by side.
    pub fn windows(&self) -> Vec<(u32, Vec<u8>)> {
        WINDOWS
            .into_iter()
            .map(|side| (side, windows_picture(&scaled(&self.picture, side))))
            .collect()
    }
}

/// Scales with colours weighted by opacity, so what is hidden under transparent
/// pixels does not leave a fringe.
fn scaled(source: &RgbaImage, side: u32) -> RgbaImage {
    if source.width() == side {
        return source.clone();
    }
    let weighted = Rgba32FImage::from_fn(source.width(), source.height(), |x, y| {
        let [r, g, b, a] = source.get_pixel(x, y).0.map(|c| f32::from(c) / 255.0);
        Rgba([r * a, g * a, b * a, a])
    });
    let small = imageops::resize(&weighted, side, side, imageops::FilterType::Triangle);
    RgbaImage::from_fn(side, side, |x, y| {
        let [r, g, b, a] = small.get_pixel(x, y).0;
        if a <= 0.0 {
            return Rgba([0; 4]);
        }
        let color = |c: f32| (c / a * 255.0).round() as u8;
        Rgba([color(r), color(g), color(b), (a * 255.0).round() as u8])
    })
}

fn encode_png(picture: &RgbaImage) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    picture
        .write_to(&mut bytes, ImageFormat::Png)
        .expect("a picture in memory can always be written as PNG");
    bytes.into_inner()
}

/// One picture the way Windows stores it: a PNG at 256 pixels, a bitmap below
/// that, because older dialogs read nothing else there.
fn windows_picture(picture: &RgbaImage) -> Vec<u8> {
    let side = picture.width();
    if side >= 256 {
        return encode_png(picture);
    }
    let mut out = Vec::new();
    out.extend_from_slice(&40u32.to_le_bytes()); // BITMAPINFOHEADER
    out.extend_from_slice(&side.to_le_bytes());
    out.extend_from_slice(&(side * 2).to_le_bytes()); // colours and mask
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]); // uncompressed; the rest is optional
    for y in (0..side).rev() {
        for x in 0..side {
            let [r, g, b, a] = picture.get_pixel(x, y).0;
            out.extend_from_slice(&[b, g, r, a]);
        }
    }
    // The mask of one bit per pixel, for readers that ignore opacity.
    for y in (0..side).rev() {
        let mut row = vec![0u8; side.div_ceil(32) as usize * 4];
        for x in (0..side).filter(|x| picture.get_pixel(*x, y).0[3] == 0) {
            row[x as usize / 8] |= 0x80 >> (x % 8);
        }
        out.extend_from_slice(&row);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(width: u32, height: u32) -> Vec<u8> {
        encode_png(&RgbaImage::from_fn(width, height, |x, _| {
            if x < width / 2 {
                Rgba([200, 40, 20, 255])
            } else {
                Rgba([0, 0, 0, 0])
            }
        }))
    }

    #[test]
    fn unusable_pictures_say_what_to_choose() {
        for bytes in [&b"no"[..], b"", &picture(300, 300)[..200]] {
            let error = Icon::read(bytes).err().unwrap();
            assert!(error.to_string().contains("PNG"), "{error}");
        }
    }

    #[test]
    fn small_and_oblong_pictures_work_with_a_note() {
        assert!(Icon::read(&picture(512, 512)).unwrap().note.is_none());
        let icon = Icon::read(&picture(100, 60)).unwrap();
        let note = icon.note.as_deref().unwrap();
        assert!(note.contains("square") && note.contains("100 pixels"));
        assert_eq!(icon.picture.dimensions(), (256, 256));
        // The empty border is above and below.
        assert_eq!(icon.picture.get_pixel(20, 10).0[3], 0);
        assert_eq!(icon.picture.get_pixel(20, 128).0, [200, 40, 20, 255]);
        assert_eq!(
            Icon::read(&picture(2000, 2000)).unwrap().picture.width(),
            1024
        );
    }

    #[test]
    fn the_icns_adds_up_and_enlarges_nothing() {
        let icns = Icon::read(&picture(512, 512)).unwrap().icns();
        let be = |at: usize| u32::from_be_bytes(icns[at..at + 4].try_into().unwrap()) as usize;
        assert_eq!(be(4), icns.len());
        let (mut at, mut kinds) = (8, Vec::new());
        while at < icns.len() {
            kinds.push(icns[at..at + 4].to_vec());
            assert_eq!(&icns[at + 9..at + 12], b"PNG");
            at += be(at + 4);
        }
        assert_eq!(at, icns.len());
        assert!(kinds.contains(&b"ic09".to_vec()));
        assert!(!kinds.contains(&b"ic10".to_vec()));
    }

    #[test]
    fn the_edge_of_a_shape_keeps_its_color() {
        let icon = Icon::read(&picture(513, 513)).unwrap();
        let small = scaled(&icon.picture, 16);
        let edge: Vec<_> = small
            .pixels()
            .filter(|p| (1..255).contains(&p[3]))
            .collect();
        assert!(!edge.is_empty());
        for p in edge {
            assert!(p[0].abs_diff(200) <= 1 && p[1].abs_diff(40) <= 1, "{p:?}");
        }
    }

    #[test]
    fn the_standard_icon_has_the_color_of_the_application() {
        let icon = Icon::standard(0x00_7A_FF);
        assert_eq!(icon.picture.get_pixel(0, 0).0[3], 0, "round corners");
        assert_eq!(icon.picture.get_pixel(512, 150).0, [0, 0x7A, 0xFF, 255]);
        assert_eq!(icon.picture.get_pixel(512, 340).0, [255, 255, 255, 255]);
        let pale = Icon::standard(0xFF_F0_80);
        assert!(
            pale.picture.get_pixel(512, 340).0[0] < 50,
            "dark on a light tile"
        );
    }
}
