//! Profile pictures on disk: fetched once per email, resampled to the size
//! they are drawn at, and remembered when the person has none.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use image::imageops::FilterType;

/// A person with no picture is asked about again after this long.
const MISSING_FOR: Duration = Duration::from_hours(7 * 24);

/// The folder of pictures, one PNG per server and email.
pub struct Avatars {
    dir: PathBuf,
}

/// What the folder knows of a person.
#[derive(Debug, PartialEq, Eq)]
pub enum Known {
    Picture(PathBuf),
    /// Asked recently: they have no picture.
    Missing,
    Unknown,
}

impl Avatars {
    #[must_use]
    pub fn new(dir: PathBuf) -> Avatars {
        Avatars { dir }
    }

    fn base(&self, host: &str, email: &str) -> PathBuf {
        let key = format!("{host}\n{}", email.trim().to_lowercase());
        // FNV-1a: a stable file name that does not show the email.
        let hash = key.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
        self.dir.join(format!("{hash:016x}"))
    }

    #[must_use]
    pub fn known(&self, host: &str, email: &str) -> Known {
        let base = self.base(host, email);
        let png = base.with_extension("png");
        if png.is_file() {
            return Known::Picture(png);
        }
        let recent = std::fs::metadata(base.with_extension("none"))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age < MISSING_FOR);
        if recent {
            Known::Missing
        } else {
            Known::Unknown
        }
    }

    /// Keeps the picture in `bytes` at `size` pixels square. None when it is
    /// not an image this build reads, or the folder cannot be written.
    #[must_use]
    pub fn store(&self, host: &str, email: &str, bytes: &[u8], size: u32) -> Option<PathBuf> {
        let png = resample(bytes, size)?;
        let path = self.base(host, email).with_extension("png");
        write(&path, &png).ok()?;
        Some(path)
    }

    pub fn mark_missing(&self, host: &str, email: &str) {
        let _ = write(&self.base(host, email).with_extension("none"), b"");
    }
}

fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

/// The image in `bytes`, cut to a centred square and resampled to `size`
/// pixels, as PNG.
#[must_use]
pub fn resample(bytes: &[u8], size: u32) -> Option<Vec<u8>> {
    let img = image::load_from_memory(bytes).ok()?;
    let edge = img.width().min(img.height());
    if edge == 0 || size == 0 {
        return None;
    }
    let square = img.crop_imm(
        (img.width() - edge) / 2,
        (img.height() - edge) / 2,
        edge,
        edge,
    );
    let small = square.resize_exact(size, size, FilterType::Lanczos3);
    let mut out = Cursor::new(Vec::new());
    small.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(w: u32, h: u32) -> Vec<u8> {
        let img =
            image::RgbaImage::from_fn(w, h, |x, _| image::Rgba([(x % 255) as u8, 90, 160, 255]));
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn resamples_to_a_square() {
        let png = resample(&picture(120, 80), 32).unwrap();
        let back = image::load_from_memory(&png).unwrap();
        assert_eq!((back.width(), back.height()), (32, 32));
        assert_eq!(resample(b"not an image", 32), None);
    }

    #[test]
    fn remembers_pictures_and_people_without() {
        let dir = tempfile::tempdir().unwrap();
        let avatars = Avatars::new(dir.path().join("avatars"));
        let host = "gitlab.example.com";
        assert_eq!(avatars.known(host, "ann@example.org"), Known::Unknown);
        let path = avatars
            .store(host, "Ann@Example.org", &picture(64, 64), 36)
            .unwrap();
        assert_eq!(avatars.known(host, "ann@example.org"), Known::Picture(path));
        assert_eq!(
            avatars.known("github.com", "ann@example.org"),
            Known::Unknown
        );
        avatars.mark_missing(host, "bea@example.org");
        assert_eq!(avatars.known(host, "bea@example.org"), Known::Missing);
    }
}
