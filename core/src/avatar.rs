//! Profile pictures on disk: fetched once per email, resampled to the size
//! they are drawn at, and remembered when the person has none.

use std::fmt::Write as _;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use image::imageops::FilterType;
use sha2::{Digest, Sha256};

use crate::forge::{Api, query_value};
use crate::model::RemoteKind;
use crate::token::is_github_com;

/// A person with no picture is asked about again after this long.
const MISSING_FOR: Duration = Duration::from_hours(7 * 24);

/// The mark of a person with no picture. Older versions wrote `.none` after
/// asking only the project's server: those marks are ignored, so people
/// get asked again with the other sources.
const MISSING: &str = "missing";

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
        let recent = std::fs::metadata(base.with_extension(MISSING))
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
        let _ = write(&self.base(host, email).with_extension(MISSING), b"");
    }
}

/// Where a profile picture can come from, in the order they are tried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The project's own server: GitLab's `avatar?email=`, or the GitHub
    /// account that made the commit.
    Forge,
    /// GitHub's picture of the account that has this email, even a
    /// co-author's, which the commits API does not name.
    GitHubByEmail,
    /// Gravatar, by the SHA-256 of the email.
    Gravatar,
}

/// The lookups the user allows beyond the project's own server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lookups {
    pub github_by_email: bool,
    pub gravatar: bool,
}

/// The sources to try for the people of a project on `host`. `forge` says
/// whether its API can be asked (there is a token). GitHub by email is the
/// project's own server for github.com, so it needs no permission there.
#[must_use]
pub fn sources(kind: RemoteKind, host: &str, forge: bool, lookups: Lookups) -> Vec<Source> {
    let mut out = Vec::new();
    if forge && kind != RemoteKind::Other {
        out.push(Source::Forge);
    }
    if (kind == RemoteKind::GitHub && is_github_com(host)) || lookups.github_by_email {
        out.push(Source::GitHubByEmail);
    }
    if lookups.gravatar {
        out.push(Source::Gravatar);
    }
    out
}

/// The sources for one person. An assistant's address (Claude Code's
/// `noreply@anthropic.com`) may always be looked up on GitHub by email:
/// it names no colleague, and the project's server never has its picture.
#[must_use]
pub fn sources_for(sources: &[Source], email: &str) -> Vec<Source> {
    let mut out = sources.to_vec();
    if is_assistant(email) && !out.contains(&Source::GitHubByEmail) {
        let at = usize::from(out.first() == Some(&Source::Forge));
        out.insert(at, Source::GitHubByEmail);
    }
    out
}

/// The address of `email`'s picture at `source`, `size` pixels square.
/// None for the forge, whose API gives the address.
#[must_use]
pub fn source_url(source: Source, email: &str, size: u32) -> Option<String> {
    let email = email.trim().to_lowercase();
    match source {
        Source::Forge => None,
        Source::GitHubByEmail => Some(format!(
            "https://avatars.githubusercontent.com/u/e?email={}&s={size}",
            query_value(&email)
        )),
        Source::Gravatar => {
            let hash = Sha256::digest(email.as_bytes());
            let hex = hash.iter().fold(String::new(), |mut out, b| {
                let _ = write!(out, "{b:02x}");
                out
            });
            Some(format!(
                "https://www.gravatar.com/avatar/{hex}?s={size}&d=404"
            ))
        }
    }
}

/// GitHub answers an email it does not know with a drawn pattern, always
/// 420 pixels square, where a real picture comes at the size asked.
fn is_identicon(bytes: &[u8], size: u32) -> bool {
    let dims = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.into_dimensions().ok());
    size != IDENTICON && dims == Some((IDENTICON, IDENTICON))
}

const IDENTICON: u32 = 420;

/// Finds `email`'s picture in `sources`, in order, and keeps the first. The
/// forge's address, when its API gave one, is `forge_url`. None when no
/// source has one: the caller marks the person as missing.
pub fn find_picture(
    api: &dyn Api,
    avatars: &Avatars,
    host: &str,
    email: &str,
    forge_url: Option<&str>,
    sources: &[Source],
    size: u32,
) -> Option<PathBuf> {
    for &source in sources {
        let url = match source {
            Source::Forge => forge_url.map(str::to_owned),
            other => source_url(other, email, size),
        };
        let Some(url) = url else { continue };
        let bytes = match api.fetch(&url) {
            Ok(b) => b,
            Err(e) => {
                log::debug!("avatar from {source:?}: {e}");
                continue;
            }
        };
        if source == Source::GitHubByEmail && is_identicon(&bytes, size) {
            continue;
        }
        if let Some(path) = avatars.store(host, email, &bytes, size) {
            log::debug!("avatar found on {source:?}");
            return Some(path);
        }
    }
    None
}

/// Whether the address is a bot's or an assistant's rather than a
/// person's: `noreply@…` (Claude Code's co-author), `…[bot]@…`, `renovate-bot@…`.
/// GitHub's private addresses (`123+ann@users.noreply.github.com`) are people.
#[must_use]
pub fn is_assistant(email: &str) -> bool {
    let email = email.trim().to_lowercase();
    let local = email.split('@').next().unwrap_or_default();
    local == "noreply"
        || local == "no-reply"
        || local.contains("[bot]")
        || local
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| word == "bot" || word == "bots")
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
    use std::collections::HashMap;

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
    fn only_assistants_reach_github_from_another_server() {
        use Source::{Forge, GitHubByEmail};
        let none = Lookups {
            github_by_email: false,
            gravatar: false,
        };
        let base = sources(RemoteKind::GitLab, "gitlab.example.com", true, none);
        assert_eq!(sources_for(&base, "ann@example.org"), [Forge]);
        assert_eq!(
            sources_for(&base, "noreply@anthropic.com"),
            [Forge, GitHubByEmail]
        );
    }

    #[test]
    fn sources_come_in_order() {
        use Source::{Forge, GitHubByEmail, Gravatar};
        let all = Lookups {
            github_by_email: true,
            gravatar: true,
        };
        let none = Lookups {
            github_by_email: false,
            gravatar: false,
        };
        assert_eq!(
            sources(RemoteKind::GitLab, "gitlab.example.com", true, all),
            [Forge, GitHubByEmail, Gravatar]
        );
        assert_eq!(
            sources(RemoteKind::GitLab, "gitlab.example.com", true, none),
            [Forge]
        );
        // github.com's pictures by email come from the project's own server.
        assert_eq!(
            sources(RemoteKind::GitHub, "github.com", false, none),
            [GitHubByEmail]
        );
        assert_eq!(
            sources(RemoteKind::GitHub, "github.example.com", true, none),
            [Forge]
        );
        assert_eq!(
            sources(RemoteKind::Other, "git.example.com", true, all),
            [GitHubByEmail, Gravatar]
        );
    }

    #[test]
    fn source_addresses() {
        assert_eq!(
            source_url(Source::GitHubByEmail, " NoReply@Anthropic.com", 36).unwrap(),
            "https://avatars.githubusercontent.com/u/e?email=noreply%40anthropic.com&s=36"
        );
        // Gravatar's example: the SHA-256 of the trimmed, lowercase address.
        assert_eq!(
            source_url(Source::Gravatar, "MyEmailAddress@example.com ", 80).unwrap(),
            "https://www.gravatar.com/avatar/84059b07d4be67b806386c0aad8070a23f18836bbaae342275dc0a83414c32ee?s=80&d=404"
        );
        assert_eq!(source_url(Source::Forge, "a@b.c", 36), None);
    }

    #[test]
    fn bots_and_assistants() {
        for bot in [
            "noreply@anthropic.com",
            "no-reply@example.com",
            "49699333+dependabot[bot]@users.noreply.github.com",
            "renovate-bot@example.org",
            "ci.bot@example.org",
        ] {
            assert!(is_assistant(bot), "{bot}");
        }
        for person in [
            "ann@example.org",
            "123+ann@users.noreply.github.com",
            "talbot@example.org",
            "abbott@example.org",
        ] {
            assert!(!is_assistant(person), "{person}");
        }
    }

    struct Pictures(HashMap<String, Vec<u8>>);

    impl Api for Pictures {
        fn available(&self, _: RemoteKind, _: &str) -> bool {
            true
        }
        fn get(&self, _: RemoteKind, _: &str, _: &str) -> Result<Vec<u8>, crate::ForgeError> {
            Err(crate::ForgeError::Unsupported)
        }
        fn fetch(&self, url: &str) -> Result<Vec<u8>, crate::ForgeError> {
            let prefix = url.split('?').next().unwrap_or_default();
            self.0
                .get(prefix)
                .cloned()
                .ok_or_else(|| crate::ForgeError::Failed("HTTP 404".into()))
        }
    }

    #[test]
    fn the_first_source_with_a_picture_wins() {
        let dir = tempfile::tempdir().unwrap();
        let avatars = Avatars::new(dir.path().to_path_buf());
        let github = "https://avatars.githubusercontent.com/u/e".to_owned();
        let all = [Source::Forge, Source::GitHubByEmail, Source::Gravatar];
        // No forge address, and GitHub draws a pattern: Gravatar is asked.
        let gravatar = source_url(Source::Gravatar, "ann@example.org", 36).unwrap();
        let api = Pictures(HashMap::from([
            (github.clone(), picture(420, 420)),
            (
                gravatar.split('?').next().unwrap().to_owned(),
                picture(36, 36),
            ),
        ]));
        let found = find_picture(&api, &avatars, "h", "ann@example.org", None, &all, 36);
        assert!(found.is_some());
        // GitHub's real picture comes at the size asked: it wins over Gravatar.
        let api = Pictures(HashMap::from([(github, picture(36, 36))]));
        let found = find_picture(&api, &avatars, "h", "bea@example.org", None, &all, 36);
        assert!(found.is_some());
        // Nothing anywhere.
        let api = Pictures(HashMap::new());
        assert_eq!(
            find_picture(&api, &avatars, "h", "cy@example.org", None, &all, 36),
            None
        );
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
