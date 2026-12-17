//! Screenshots and visual comparison.
//!
//! # How windows are captured
//!
//! [`capture_window`] uses `PrintWindow` with `PW_RENDERFULLCONTENT`: the
//! Desktop Window Manager renders the window's own composed content into a
//! bitmap. Compared with the alternative, Windows.Graphics.Capture:
//!
//! * it captures a window that is **covered by other windows or partly
//!   off-screen** without bringing it forward - a test never has to disturb
//!   the desktop to take evidence;
//! * it is synchronous and needs no Direct3D device, frame pool or WinRT
//!   apartment, and it never draws the yellow capture border;
//! * it works for GDI, DirectComposition, and windowed/borderless Direct3D
//!   content on Windows 8.1 and later.
//!
//! Limits: a **minimised** window cannot be captured (and restoring it would
//! disturb the desktop, so that is reported as an error instead); **exclusive
//! fullscreen** games bypass the compositor and come back black or stale -
//! run them windowed/borderless; windows that opt out of capture
//! (`WDA_EXCLUDEFROMCAPTURE`, DRM video) are black; elevated windows may
//! refuse; there is no video. Windows.Graphics.Capture would be the route to
//! frame streams and recording and is deliberately not included.
//!
//! [`capture_screen_region`] copies pixels from the screen as currently
//! displayed, so it sees whatever is on top.

use crate::error::{Result, WinTestError};
use crate::sys;
use crate::types::{Rect, WindowHandle};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// An 8-bit RGBA image, rows top to bottom.
#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Image({}x{})", self.width, self.height)
    }
}

impl Image {
    /// Wrap raw RGBA bytes; the length must be exactly `width * height * 4`.
    pub fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Result<Self> {
        let expected = width as usize * height as usize * 4;
        if rgba.len() != expected {
            return Err(WinTestError::Image(format!(
                "{width}x{height} needs {expected} bytes of RGBA, got {}",
                rgba.len()
            )));
        }
        Ok(Self {
            width,
            height,
            rgba,
        })
    }

    /// A single-colour image.
    pub fn filled(width: u32, height: u32, rgba: [u8; 4]) -> Self {
        Self {
            width,
            height,
            rgba: rgba.repeat(width as usize * height as usize),
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }

    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = (y as usize * self.width as usize + x as usize) * 4;
        Some([
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ])
    }

    pub fn set_pixel(&mut self, x: u32, y: u32, rgba: [u8; 4]) {
        if x < self.width && y < self.height {
            let i = (y as usize * self.width as usize + x as usize) * 4;
            self.rgba[i..i + 4].copy_from_slice(&rgba);
        }
    }

    /// The part of the image inside `area` (image coordinates), clamped to the
    /// image. Fails if nothing is left.
    pub fn crop(&self, area: Rect) -> Result<Image> {
        let left = area.left.clamp(0, self.width as i32) as u32;
        let top = area.top.clamp(0, self.height as i32) as u32;
        let right = area.right.clamp(0, self.width as i32) as u32;
        let bottom = area.bottom.clamp(0, self.height as i32) as u32;
        if right <= left || bottom <= top {
            return Err(WinTestError::Image(format!(
                "crop {area:?} lies outside the {}x{} image",
                self.width, self.height
            )));
        }
        let (w, h) = (right - left, bottom - top);
        let mut rgba = Vec::with_capacity(w as usize * h as usize * 4);
        for y in top..bottom {
            let start = (y as usize * self.width as usize + left as usize) * 4;
            rgba.extend_from_slice(&self.rgba[start..start + w as usize * 4]);
        }
        Ok(Image {
            width: w,
            height: h,
            rgba,
        })
    }

    /// Number of distinct colours, counted up to `cap`. A capture with a
    /// single colour is usually a failed (black) capture.
    pub fn distinct_colors(&self, cap: usize) -> usize {
        let mut seen = std::collections::HashSet::new();
        for px in self.rgba.as_chunks::<4>().0 {
            seen.insert([px[0], px[1], px[2]]);
            if seen.len() >= cap {
                break;
            }
        }
        seen.len()
    }

    pub fn to_png(&self) -> Result<Vec<u8>> {
        if self.width == 0 || self.height == 0 {
            return Err(WinTestError::Image("cannot encode an empty image".into()));
        }
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, self.width, self.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc
            .write_header()
            .map_err(|e| WinTestError::Image(format!("png header: {e}")))?;
        writer
            .write_image_data(&self.rgba)
            .map_err(|e| WinTestError::Image(format!("png data: {e}")))?;
        writer
            .finish()
            .map_err(|e| WinTestError::Image(format!("png finish: {e}")))?;
        Ok(out)
    }

    /// Decode a PNG (8-bit RGB or RGBA, as written by [`Image::to_png`] and
    /// most tools).
    pub fn from_png(bytes: &[u8]) -> Result<Image> {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder
            .read_info()
            .map_err(|e| WinTestError::Image(format!("png: {e}")))?;
        let size = reader
            .output_buffer_size()
            .ok_or_else(|| WinTestError::Image("png: image too large for memory".into()))?;
        let mut buf = vec![0u8; size];
        let info = reader
            .next_frame(&mut buf)
            .map_err(|e| WinTestError::Image(format!("png: {e}")))?;
        buf.truncate(info.buffer_size());
        let rgba = match info.color_type {
            png::ColorType::Rgba => buf,
            png::ColorType::Rgb => buf
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect(),
            png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
            png::ColorType::GrayscaleAlpha => buf
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[0], p[0], p[1]])
                .collect(),
            other => {
                return Err(WinTestError::Image(format!(
                    "png: unsupported colour type {other:?}"
                )));
            }
        };
        Image::from_rgba(info.width, info.height, rgba)
    }

    /// Write the image as a PNG file, creating parent directories.
    pub fn save_png(&self, path: &Path) -> Result<SavedImage> {
        let bytes = self.to_png()?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| WinTestError::io(parent.display(), e))?;
        }
        std::fs::write(path, &bytes).map_err(|e| WinTestError::io(path.display(), e))?;
        Ok(SavedImage {
            path: path.to_path_buf(),
            width: self.width,
            height: self.height,
            size_bytes: bytes.len() as u64,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedImage {
    pub path: std::path::PathBuf,
    pub width: u32,
    pub height: u32,
    pub size_bytes: u64,
}

/// Capture a whole top-level (or child) window, including its frame, even when
/// it is covered by other windows. See the module documentation for limits.
pub fn capture_window(window: WindowHandle) -> Result<Image> {
    sys::capture_window(window)
}

/// Capture part of a window. `area` is relative to the window's top-left
/// corner, in physical pixels.
pub fn capture_window_region(window: WindowHandle, area: Rect) -> Result<Image> {
    capture_window(window)?.crop(area)
}

/// Copy a rectangle of the screen as currently displayed (virtual-desktop
/// coordinates, physical pixels). Unlike [`capture_window`] this sees whatever
/// is on top, including other applications.
pub fn capture_screen_region(area: Rect) -> Result<Image> {
    if area.is_empty() {
        return Err(WinTestError::Invalid(format!(
            "empty capture region {area:?}"
        )));
    }
    sys::capture_screen(area)
}

/// Result of comparing two images pixel by pixel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiffReport {
    pub width: u32,
    pub height: u32,
    pub total_pixels: u64,
    pub different_pixels: u64,
    /// `different_pixels / total_pixels * 100`.
    pub percent_different: f64,
    /// Smallest rectangle containing every differing pixel (image coordinates).
    pub changed_area: Option<Rect>,
    /// The images had different dimensions. The comparison then covers the
    /// union of both, and every pixel present in only one counts as different.
    pub size_mismatch: bool,
}

impl DiffReport {
    pub fn identical(&self) -> bool {
        self.different_pixels == 0 && !self.size_mismatch
    }
}

fn differs(a: Option<[u8; 4]>, b: Option<[u8; 4]>, tolerance: u8) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a
            .iter()
            .zip(b.iter())
            .any(|(x, y)| x.abs_diff(*y) > tolerance),
        _ => true,
    }
}

fn compare(
    a: &Image,
    b: &Image,
    tolerance: u8,
    mut on_pixel: impl FnMut(u32, u32, bool),
) -> DiffReport {
    let (width, height) = (a.width.max(b.width), a.height.max(b.height));
    let mut different = 0u64;
    let mut area: Option<Rect> = None;
    for y in 0..height {
        for x in 0..width {
            let d = differs(a.pixel(x, y), b.pixel(x, y), tolerance);
            if d {
                different += 1;
                let (xi, yi) = (x as i32, y as i32);
                area = Some(match area {
                    None => Rect::new(xi, yi, xi + 1, yi + 1),
                    Some(r) => Rect::new(
                        r.left.min(xi),
                        r.top.min(yi),
                        r.right.max(xi + 1),
                        r.bottom.max(yi + 1),
                    ),
                });
            }
            on_pixel(x, y, d);
        }
    }
    let total = width as u64 * height as u64;
    DiffReport {
        width,
        height,
        total_pixels: total,
        different_pixels: different,
        percent_different: if total == 0 {
            0.0
        } else {
            different as f64 * 100.0 / total as f64
        },
        changed_area: area,
        size_mismatch: a.width != b.width || a.height != b.height,
    }
}

/// Compare two images. A pixel differs when any RGBA channel differs by more
/// than `tolerance` (0 = exact; a small value absorbs anti-aliasing noise).
pub fn diff(a: &Image, b: &Image, tolerance: u8) -> DiffReport {
    compare(a, b, tolerance, |_, _, _| {})
}

/// Like [`diff`], and also renders a difference image: unchanged pixels are a
/// dimmed greyscale of `a`, differing pixels are solid red.
pub fn diff_image(a: &Image, b: &Image, tolerance: u8) -> (DiffReport, Image) {
    let (width, height) = (a.width.max(b.width), a.height.max(b.height));
    let mut out = Image::filled(width, height, [0, 0, 0, 255]);
    let report = compare(a, b, tolerance, |x, y, different| {
        let px = if different {
            [255, 0, 0, 255]
        } else {
            let [r, g, bl, _] = a.pixel(x, y).unwrap_or([0, 0, 0, 255]);
            let grey = ((r as u32 * 30 + g as u32 * 59 + bl as u32 * 11) / 100) as u8;
            let dim = 128 + grey / 2;
            [dim, dim, dim, 255]
        };
        out.set_pixel(x, y, px);
    });
    (report, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_round_trip_preserves_pixels() {
        let mut img = Image::filled(7, 5, [10, 20, 30, 255]);
        img.set_pixel(3, 2, [200, 100, 50, 128]);
        let bytes = img.to_png().unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        let back = Image::from_png(&bytes).unwrap();
        assert_eq!(back, img);
        assert_eq!(back.pixel(3, 2), Some([200, 100, 50, 128]));
    }

    #[test]
    fn rejects_bad_buffers_and_empty_images() {
        assert!(Image::from_rgba(2, 2, vec![0; 15]).is_err());
        assert!(Image::filled(0, 4, [0; 4]).to_png().is_err());
        assert!(Image::from_png(b"not a png").is_err());
    }

    #[test]
    fn identical_images_have_no_difference() {
        let a = Image::filled(20, 10, [1, 2, 3, 255]);
        let r = diff(&a, &a.clone(), 0);
        assert!(r.identical());
        assert_eq!(r.percent_different, 0.0);
        assert_eq!(r.changed_area, None);
    }

    #[test]
    fn reports_percentage_and_bounding_box_of_a_change() {
        let a = Image::filled(10, 10, [0, 0, 0, 255]);
        let mut b = a.clone();
        for (x, y) in [(2, 3), (5, 3), (4, 6)] {
            b.set_pixel(x, y, [255, 255, 255, 255]);
        }
        let r = diff(&a, &b, 0);
        assert_eq!(r.different_pixels, 3);
        assert_eq!(r.total_pixels, 100);
        assert!((r.percent_different - 3.0).abs() < 1e-9);
        assert_eq!(r.changed_area, Some(Rect::new(2, 3, 6, 7)));
        assert!(!r.identical());
    }

    #[test]
    fn tolerance_absorbs_small_channel_differences_only() {
        let a = Image::filled(4, 4, [100, 100, 100, 255]);
        let mut b = a.clone();
        b.set_pixel(0, 0, [104, 97, 100, 255]);
        b.set_pixel(1, 1, [100, 100, 130, 255]);
        assert_eq!(diff(&a, &b, 0).different_pixels, 2);
        let tolerant = diff(&a, &b, 5);
        assert_eq!(tolerant.different_pixels, 1);
        assert_eq!(tolerant.changed_area, Some(Rect::new(1, 1, 2, 2)));
    }

    #[test]
    fn size_mismatch_counts_the_uncovered_area() {
        let a = Image::filled(4, 4, [9, 9, 9, 255]);
        let b = Image::filled(6, 4, [9, 9, 9, 255]);
        let r = diff(&a, &b, 0);
        assert!(r.size_mismatch);
        assert_eq!(r.different_pixels, 8);
        assert_eq!(r.changed_area, Some(Rect::new(4, 0, 6, 4)));
        assert!(!r.identical());
    }

    #[test]
    fn diff_image_marks_changes_red() {
        let a = Image::filled(5, 5, [255, 255, 255, 255]);
        let mut b = a.clone();
        b.set_pixel(1, 4, [0, 0, 0, 255]);
        let (report, img) = diff_image(&a, &b, 0);
        assert_eq!(report.different_pixels, 1);
        assert_eq!(img.pixel(1, 4), Some([255, 0, 0, 255]));
        assert_eq!(img.pixel(0, 0), Some([255, 255, 255, 255]));
        assert!(Image::from_png(&img.to_png().unwrap()).is_ok());
    }

    #[test]
    fn crop_clamps_and_rejects_empty_results() {
        let mut img = Image::filled(10, 10, [0, 0, 0, 255]);
        img.set_pixel(9, 9, [1, 2, 3, 255]);
        let c = img.crop(Rect::new(8, 8, 50, 50)).unwrap();
        assert_eq!((c.width(), c.height()), (2, 2));
        assert_eq!(c.pixel(1, 1), Some([1, 2, 3, 255]));
        assert!(img.crop(Rect::new(20, 20, 30, 30)).is_err());
        assert_eq!(img.distinct_colors(8), 2);
    }

    #[test]
    fn save_png_creates_directories_and_reports_size() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("evidence").join("shot.png");
        let saved = Image::filled(3, 2, [5, 6, 7, 255]).save_png(&path).unwrap();
        assert_eq!((saved.width, saved.height), (3, 2));
        assert_eq!(saved.size_bytes, std::fs::metadata(&path).unwrap().len());
    }
}
