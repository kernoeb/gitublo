//! The old and new versions of an image in a diff, read with gix or from
//! the disk, and decoded to pixels the UI can draw. Nothing here writes.

use std::fs;
use std::io::Cursor;
use std::path::Path;

use image::imageops::FilterType;

use crate::status::empty_tree;
use crate::{Error, gitx};

/// Above this size a version is not read: decoding it would cost too much memory.
pub const MAX_IMAGE_BYTES: u64 = 64 * 1024 * 1024;

/// The formats the image view draws, by file extension.
const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];

/// Whether the image view can show the file at `path`, from its extension.
#[must_use]
pub fn is_image(path: &str) -> bool {
    has_extension(path, EXTENSIONS)
}

/// Whether the file at `path` is Markdown, from its extension.
#[must_use]
pub fn is_markdown(path: &str) -> bool {
    has_extension(path, &["md", "markdown"])
}

fn has_extension(path: &str, extensions: &[&str]) -> bool {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| extensions.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Which two versions of a file a diff compares.
#[derive(Clone, Copy, Debug)]
pub enum Versions<'a> {
    /// HEAD against the file on disk, as the uncommitted changes show.
    Working,
    /// A commit against its first parent.
    Commit(&'a str),
    /// One commit against another, as the whole branch shows.
    Range { from: &'a str, to: &'a str },
}

/// One version of an image: its bytes, or why they were not read.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Version {
    /// The file is not in this version: added or deleted.
    Missing,
    Bytes(Vec<u8>),
    /// Over [`MAX_IMAGE_BYTES`]: only its size in bytes.
    TooBig(u64),
}

/// The old and new version of one image.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ImagePair {
    pub old: Version,
    pub new: Version,
}

/// The old and new version of the image at `new_path` (at `old_path` on the
/// old side, for a rename), as `versions` compares them.
///
/// # Errors
///
/// When the repository, a commit or a file on disk cannot be read.
pub fn image_pair(
    repo_path: &Path,
    versions: Versions<'_>,
    old_path: &str,
    new_path: &str,
) -> Result<ImagePair, Error> {
    let (old, new) = pair(repo_path, versions, Some(old_path), new_path)?;
    Ok(ImagePair { old, new })
}

/// The new version of the file at `path`, as `versions` compares it.
///
/// # Errors
///
/// When the repository, a commit or the file on disk cannot be read.
pub fn new_version(repo_path: &Path, versions: Versions<'_>, path: &str) -> Result<Version, Error> {
    pair(repo_path, versions, None, path).map(|(_, new)| new)
}

/// Both versions of a file; the old one only when `old_path` is given.
fn pair(
    repo_path: &Path,
    versions: Versions<'_>,
    old_path: Option<&str>,
    new_path: &str,
) -> Result<(Version, Version), Error> {
    let repo = gitx::open(repo_path)?;
    let err = |what: &str, e: &dyn std::fmt::Display| Error::Git {
        path: repo_path.to_path_buf(),
        command: format!("{what} (gix)"),
        message: e.to_string(),
    };
    let commit = |rev: &str| {
        repo.rev_parse_single(rev)
            .map_err(|e| err("rev-parse", &e))?
            .object()
            .and_then(gix::Object::peel_to_commit)
            .map_err(|e| err("peel", &e))
    };
    let blob_at = |c: Option<gix::Commit<'_>>, rel: Option<&str>| -> Result<Version, Error> {
        let (Some(c), Some(rel)) = (c, rel) else {
            return Ok(Version::Missing);
        };
        let tree = c.tree().map_err(|e| err("tree", &e))?;
        let Some(entry) = tree
            .lookup_entry_by_path(rel)
            .map_err(|e| err("lookup", &e))?
            .filter(|e| e.mode().is_blob())
        else {
            return Ok(Version::Missing);
        };
        let header = repo
            .find_header(entry.object_id())
            .map_err(|e| err("header", &e))?;
        if header.size() > MAX_IMAGE_BYTES {
            return Ok(Version::TooBig(header.size()));
        }
        let object = entry.object().map_err(|e| err("blob", &e))?;
        Ok(Version::Bytes(object.detach().data))
    };
    let first_parent = |c: &gix::Commit<'_>| -> Result<Option<gix::Commit<'_>>, Error> {
        match c.parent_ids().next() {
            Some(id) => Ok(Some(commit(&id.to_string())?)),
            None => Ok(None),
        }
    };
    let new = Some(new_path);
    match versions {
        Versions::Working => {
            // No HEAD yet: every file is new.
            let head = old_path.and_then(|_| repo.head_commit().ok());
            Ok((
                blob_at(head, old_path)?,
                disk_version(&repo_path.join(new_path))?,
            ))
        }
        Versions::Commit(sha) => {
            let c = commit(sha)?;
            let parent = match old_path {
                Some(_) => first_parent(&c)?,
                None => None,
            };
            Ok((blob_at(parent, old_path)?, blob_at(Some(c), new)?))
        }
        Versions::Range { from, to } => {
            let old = match old_path {
                // Before the first commit there is an empty tree, and no file.
                Some(_) if from != empty_tree(repo_path)? => {
                    blob_at(Some(commit(from)?), old_path)?
                }
                _ => Version::Missing,
            };
            Ok((old, blob_at(Some(commit(to)?), new)?))
        }
    }
}

fn disk_version(file: &Path) -> Result<Version, Error> {
    let meta = match fs::metadata(file) {
        Ok(m) if m.is_file() => m,
        Ok(_) => return Ok(Version::Missing),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Version::Missing),
        Err(e) => return Err(Error::io(file, &e)),
    };
    if meta.len() > MAX_IMAGE_BYTES {
        return Ok(Version::TooBig(meta.len()));
    }
    fs::read(file)
        .map(Version::Bytes)
        .map_err(|e| Error::io(file, &e))
}

/// An image decoded for drawing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    /// The size of the image itself, in pixels.
    pub width: u32,
    pub height: u32,
    /// The size of `pixels`: the image's own, or smaller when it was too big.
    pub drawn_width: u32,
    pub drawn_height: u32,
    /// Straight 8-bit RGBA, rows top to bottom.
    pub pixels: Vec<u8>,
}

/// Decodes `bytes` (PNG, JPEG, GIF's first frame or WebP) to RGBA. An image
/// over `max_side` pixels on a side is scaled down to it.
///
/// # Errors
///
/// When the format is unknown, the data is broken, or the image needs too
/// much memory.
pub fn decode_picture(bytes: &[u8], max_side: u32) -> Result<Picture, String> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    // A tiny file can claim a huge size: refuse it before allocating.
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(1024 * 1024 * 1024);
    reader.limits(limits);
    if reader.format().is_none() {
        return Err("Not an image this view can show".to_owned());
    }
    let img = reader.decode().map_err(|e| e.to_string())?;
    let (width, height) = (img.width(), img.height());
    if width == 0 || height == 0 {
        return Err("The image is empty".to_owned());
    }
    let img = if width.max(height) > max_side.max(1) {
        img.resize(max_side, max_side, FilterType::Triangle)
    } else {
        img
    };
    let rgba = img.into_rgba8();
    Ok(Picture {
        width,
        height,
        drawn_width: rgba.width(),
        drawn_height: rgba.height(),
        pixels: rgba.into_raw(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_fn(w, h, |x, y| {
            image::Rgba([
                u8::try_from(x).unwrap_or(0),
                u8::try_from(y).unwrap_or(0),
                0,
                128,
            ])
        });
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn image_files_by_extension() {
        assert!(is_image("assets/logo.PNG"));
        assert!(is_image("a/b.webp"));
        assert!(is_image("photo.jpeg"));
        assert!(!is_image("icon.svg"));
        assert!(!is_image("png"));
    }

    #[test]
    fn markdown_files_by_extension() {
        assert!(is_markdown("docs/USAGE.md"));
        assert!(is_markdown("README.MARKDOWN"));
        assert!(!is_markdown("notes.mdx"));
        assert!(!is_markdown("md"));
    }

    #[test]
    fn big_images_are_scaled_down() {
        let p = decode_picture(&png(300, 100), 150).unwrap();
        assert_eq!((p.width, p.height), (300, 100));
        assert_eq!((p.drawn_width, p.drawn_height), (150, 50));
        assert_eq!(p.pixels.len(), 150 * 50 * 4);
        let same = decode_picture(&png(30, 10), 150).unwrap();
        assert_eq!((same.drawn_width, same.drawn_height), (30, 10));
        assert_eq!(&same.pixels[4..8], &[1, 0, 0, 128]);
        assert!(decode_picture(b"not an image", 100).is_err());
    }
}
