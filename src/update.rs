//! Updates of the app itself, from its GitHub Releases: a signed manifest
//! names a newer version, the app downloads it in the background, and a
//! restart or the next quit installs it.

use std::fs;
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gitublo_core::{Downloads, is_loopback_http};
use nsh_core::prelude::*;
use nsh_updater::install::{Installation, Staged};
use nsh_updater::{Available, Config, Delta, Download};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::Ctx;

const CHECK_EVERY: Duration = Duration::from_hours(6);
/// A manifest is a few hundred bytes; its signature less.
const MANIFEST_LIMIT: u64 = 1024 * 1024;

/// What the project list's footer says about updates.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum State {
    #[default]
    None,
    /// A newer version the app does not install itself: installed by a
    /// system package, in a read-only folder, or its download failed.
    Available {
        version: String,
        page: String,
    },
    Downloading {
        version: String,
        percent: Option<u8>,
    },
    /// Downloaded, checked and unpacked beside the app.
    Ready {
        version: String,
        page: String,
    },
    Restarting,
}

/// What a check the user asked for found, for a short notice.
pub(crate) enum Outcome {
    UpToDate,
    Found,
    Failed,
}

pub(crate) enum Message {
    State(State),
    Asked(Outcome),
}

/// The footer's state, and the thread that checks and downloads.
#[derive(Clone)]
pub(crate) struct Updates {
    pub state: Signal<State>,
    /// `None` when this run does not update itself.
    checks: Option<Sender<bool>>,
    /// The update waiting to replace the app, once downloaded.
    staged: Arc<Mutex<Option<Staged>>>,
}

/// Where the updates come from, read from the package itself.
struct Source {
    config: Config,
    /// `owner/repo`, for the release pages.
    repo: String,
    installation: Option<Installation>,
}

impl Updates {
    /// Starts the update thread, unless this run must not update. Call it
    /// in the root component, then [`run`] once the context exists.
    pub fn start() -> (Updates, Option<UnboundedReceiver<Message>>) {
        let state = signal(State::None);
        let staged = Arc::new(Mutex::new(None));
        let source = source();
        let dir = data_dir()
            .unwrap_or_else(crate::data::cache_dir)
            .join("updates");
        let Some(source) = source else {
            let updates = Updates {
                state,
                checks: None,
                staged,
            };
            return (updates, None);
        };
        let (checks, rx) = std::sync::mpsc::channel();
        let (out, messages) = tokio::sync::mpsc::unbounded_channel();
        let worker_staged = staged.clone();
        let spawned = std::thread::Builder::new()
            .name("updates".into())
            .spawn(move || worker(&source, &dir, &rx, &out, &worker_staged));
        if let Err(e) = spawned {
            log::info!("updates: cannot start the thread: {e}");
        }
        let updates = Updates {
            state,
            checks: Some(checks),
            staged,
        };
        (updates, Some(messages))
    }

    /// Checks now. `asked`: the user chose "Check for updates…", and hears
    /// the outcome.
    pub fn check(&self, ctx: &Ctx, asked: bool) {
        match &self.checks {
            Some(checks) => {
                let _ = checks.send(asked);
            }
            None if asked => ctx.tell("This copy of Gitublo does not update itself".to_owned()),
            None => {}
        }
    }

    /// Installs the downloaded update and starts the new version.
    pub fn restart(&self) {
        let Some(staged) = self.take_staged() else {
            return;
        };
        self.state.set(State::Restarting);
        // Once the `.app` or folder is swapped, this process's own path is
        // the old app's: the restart must start the path the user knows.
        nsh_core::restart::remember_program();
        match staged.finish() {
            Ok(program) => {
                log::info!("updates: installed {}", program.display());
                nsh_core::element::desktop::restart();
            }
            Err(e) => {
                log::info!("updates: cannot install: {e}");
                self.state.set(State::None);
            }
        }
    }

    fn take_staged(&self) -> Option<Staged> {
        self.staged
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

/// Checks after the first scan and every 6 hours, shows what the update
/// thread says, and installs a downloaded update as the app quits.
pub(crate) fn run(ctx: &Ctx, messages: Option<UnboundedReceiver<Message>>) {
    let Some(mut messages) = messages else {
        return;
    };
    {
        let ctx = ctx.clone();
        let state = ctx.updates.state;
        spawn(async move {
            while let Some(message) = messages.recv().await {
                match message {
                    // A restart under way keeps its line.
                    Message::State(s) if state.get_untracked() != State::Restarting => {
                        state.set(s);
                    }
                    Message::State(_) | Message::Asked(Outcome::Found) => {}
                    Message::Asked(Outcome::UpToDate) => {
                        ctx.tell("Gitublo is up to date".to_owned());
                    }
                    Message::Asked(Outcome::Failed) => {
                        ctx.tell("Could not check for updates".to_owned());
                    }
                }
            }
        });
    }
    {
        let ctx = ctx.clone();
        let checked = std::rc::Rc::new(std::cell::Cell::new(false));
        effect(move || {
            if ctx.progress.get().done && !checked.replace(true) {
                untracked(|| check_on_schedule(&ctx));
            }
        });
    }
    {
        let ctx = ctx.clone();
        set_interval(CHECK_EVERY, move || check_on_schedule(&ctx));
    }
    let updates = ctx.updates.clone();
    nsh_core::element::desktop::on_app_quit(move || {
        if let Some(staged) = updates.take_staged() {
            match staged.finish() {
                Ok(_) => log::info!("updates: installed as the app quit"),
                Err(e) => log::info!("updates: cannot install as the app quits: {e}"),
            }
        }
        async {}
    });
}

fn check_on_schedule(ctx: &Ctx) {
    if ctx.prefs.with_untracked(|p| p.updates) {
        ctx.updates.check(ctx, false);
    }
}

/// The package's update settings: `None` for a development build, a run
/// for tests or demos, or an app packaged without them.
fn source() -> Option<Source> {
    if cfg!(debug_assertions)
        || std::env::var_os("GITUBLO_ROOTS").is_some()
        || std::env::var_os("GITUBLO_FORGE_FIXTURE").is_some()
    {
        return None;
    }
    let executable = std::env::current_exe().ok()?;
    let bytes = fs::read(config_file(&executable)?).ok()?;
    let mut config = Config::parse(&bytes)
        .map_err(|e| log::info!("updates: {e}"))
        .ok()?;
    let repo = config.github.clone()?;
    // For a local test of a packaged app: a manifest served on this
    // machine, still signed with the release key.
    if let Ok(url) = std::env::var("GITUBLO_UPDATE_URL") {
        if !is_loopback_http(&url) {
            log::info!("updates: GITUBLO_UPDATE_URL must be http://127.0.0.1 or localhost");
            return None;
        }
        log::info!("updates: checking {url}");
        config.github = None;
        config.url = Some(url);
    }
    let installation = Installation::current(&config.id, &bytes);
    Some(Source {
        config,
        repo,
        installation,
    })
}

/// `nsh-updater.json`, where `nsh package` puts it beside the executable.
fn config_file(executable: &Path) -> Option<PathBuf> {
    let dir = executable.parent()?;
    let resources = if cfg!(target_os = "macos") {
        dir.parent()?.join("Resources")
    } else {
        dir.to_owned()
    };
    Some(
        resources
            .join("nsh")
            .join("assets")
            .join(nsh_updater::CONFIG_ASSET),
    )
}

fn worker(
    source: &Source,
    dir: &Path,
    checks: &Receiver<bool>,
    out: &UnboundedSender<Message>,
    staged: &Mutex<Option<Staged>>,
) {
    let downloads = Downloads::new();
    if let Some(installation) = &source.installation {
        installation.remove_leftovers();
    }
    // The version downloaded and waiting.
    let mut ready: Option<String> = None;
    while let Ok(asked) = checks.recv() {
        let available = match check(&source.config, &downloads) {
            Ok(Some(available)) => available,
            Ok(None) => {
                if asked {
                    let _ = out.send(Message::Asked(Outcome::UpToDate));
                }
                continue;
            }
            Err(e) => {
                log::info!("updates: check failed: {e}");
                if asked {
                    let _ = out.send(Message::Asked(Outcome::Failed));
                }
                continue;
            }
        };
        if asked {
            let _ = out.send(Message::Asked(Outcome::Found));
        }
        let version = available.version.clone();
        if ready.as_ref() == Some(&version) {
            continue;
        }
        let page = format!("https://github.com/{}/releases/tag/v{version}", source.repo);
        let installation = source
            .installation
            .as_ref()
            .filter(|i| available.sha256.is_some() && i.can_install());
        let Some(installation) = installation else {
            let _ = out.send(Message::State(State::Available { version, page }));
            continue;
        };
        let _ = out.send(Message::State(State::Downloading {
            version: version.clone(),
            percent: None,
        }));
        // Staging again reuses the same folder: drop the older update first.
        drop(staged.lock().unwrap_or_else(PoisonError::into_inner).take());
        let progress = progress(out, &version);
        match download(&downloads, installation, &available, dir, progress)
            .and_then(|archive| stage(installation, &archive))
        {
            Ok(update) => {
                *staged.lock().unwrap_or_else(PoisonError::into_inner) = Some(update);
                ready = Some(version.clone());
                log::info!("updates: version {version} is ready");
                let _ = out.send(Message::State(State::Ready { version, page }));
            }
            Err(e) => {
                log::info!("updates: download of {version} failed: {e}");
                let _ = out.send(Message::State(State::Available { version, page }));
            }
        }
    }
}

/// The newer version the signed manifest offers this machine, if any.
fn check(config: &Config, downloads: &Downloads) -> Result<Option<Available>, String> {
    let manifest = downloads.get(&config.manifest_url(), MANIFEST_LIMIT)?;
    let signature = match config.signature_url() {
        Some(url) => Some(downloads.get(&url, MANIFEST_LIMIT)?),
        None => None,
    };
    config
        .check(&manifest, signature.as_deref(), &nsh_updater::platform())
        .map_err(|e| e.to_string())
}

/// Sends the percentage downloaded, each time it moves.
fn progress<'a>(out: &'a UnboundedSender<Message>, version: &'a str) -> impl FnMut(u64, u64) + 'a {
    let mut shown = None;
    move |received, total| {
        let percent = (total > 0).then(|| {
            let p = received.saturating_mul(100) / total;
            u8::try_from(p.min(100)).unwrap_or(100)
        });
        if percent != shown {
            shown = percent;
            let _ = out.send(Message::State(State::Downloading {
                version: version.to_owned(),
                percent,
            }));
        }
    }
}

/// Downloads the update: the patch from this version when the release has
/// one and the installed app is the released one, else the whole archive.
fn download(
    downloads: &Downloads,
    installation: &Installation,
    available: &Available,
    dir: &Path,
    mut progress: impl FnMut(u64, u64),
) -> Result<PathBuf, String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    if let Some(delta) = &available.delta {
        match patched(downloads, installation, delta, dir, &mut progress) {
            Ok(archive) => return Ok(archive),
            Err(e) => log::info!("updates: patch failed, downloading the whole app: {e}"),
        }
    }
    let sha256 = available.sha256.as_deref().ok_or("no SHA-256")?;
    let archive = dir.join("update.archive");
    fetch(
        downloads,
        &available.url,
        sha256,
        available.size,
        &archive,
        &mut progress,
    )?;
    Ok(archive)
}

/// Makes the new app from the installed one and a patch, as `nsh-core` does.
fn patched(
    downloads: &Downloads,
    installation: &Installation,
    delta: &Delta,
    dir: &Path,
    progress: &mut impl FnMut(u64, u64),
) -> Result<PathBuf, String> {
    let base_path = dir.join("update.base");
    let patch = dir.join("update.patch");
    let out = dir.join("update.tar");
    let result = (|| {
        let file = fs::File::create(&base_path).map_err(|e| e.to_string())?;
        let base = installation
            .delta_base(BufWriter::new(file))
            .map_err(|e| e.to_string())?;
        if base != delta.base.to_ascii_lowercase() {
            return Err(format!(
                "the installed app is not {} as released",
                delta.from
            ));
        }
        fetch(
            downloads,
            &delta.url,
            &delta.sha256,
            Some(delta.size),
            &patch,
            progress,
        )?;
        let base = fs::read(&base_path).map_err(|e| e.to_string())?;
        let applied = (|| {
            let out = BufWriter::new(fs::File::create(&out)?);
            nsh_updater::delta::apply(&base, fs::File::open(&patch)?, out, &delta.result)
        })();
        applied.map_err(|e| e.to_string())?;
        Ok(out.clone())
    })();
    let _ = fs::remove_file(&base_path);
    let _ = fs::remove_file(&patch);
    if result.is_err() {
        let _ = fs::remove_file(&out);
    }
    result
}

/// Downloads `url` to `to`, checking its size and SHA-256 on the way.
fn fetch(
    downloads: &Downloads,
    url: &str,
    sha256: &str,
    size: Option<u64>,
    to: &Path,
    progress: &mut impl FnMut(u64, u64),
) -> Result<(), String> {
    let part = to.with_extension("part");
    let result = (|| {
        let mut file = BufWriter::new(fs::File::create(&part).map_err(|e| e.to_string())?);
        let mut check = Download::new(sha256, size);
        downloads.stream(url, |chunk: &[u8], total| {
            let received = check.update(chunk).map_err(|e| e.to_string())?;
            file.write_all(chunk).map_err(|e| e.to_string())?;
            progress(received, size.or(total).unwrap_or(0));
            Ok(())
        })?;
        file.flush().map_err(|e| e.to_string())?;
        check.finish().map_err(|e| e.to_string())?;
        fs::rename(&part, to).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

/// Unpacks and checks the update beside the app, then drops the archive.
fn stage(installation: &Installation, archive: &Path) -> Result<Staged, String> {
    let staged = installation.stage(archive).map_err(|e| e.to_string());
    let _ = fs::remove_file(archive);
    staged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_file_sits_in_the_package() {
        let file = config_file(Path::new(
            "/Applications/Gitublo.app/Contents/MacOS/Gitublo",
        ));
        let file = file.unwrap();
        if cfg!(target_os = "macos") {
            assert_eq!(
                file,
                Path::new(
                    "/Applications/Gitublo.app/Contents/Resources/nsh/assets/nsh-updater.json"
                )
            );
        } else {
            assert!(file.ends_with("MacOS/nsh/assets/nsh-updater.json"));
        }
    }

    #[test]
    fn progress_moves_by_whole_percents() {
        let (out, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut report = progress(&out, "1.2.0");
        report(0, 200);
        report(1, 200);
        report(2, 200);
        report(200, 200);
        let mut seen = Vec::new();
        while let Ok(Message::State(State::Downloading { percent, .. })) = rx.try_recv() {
            seen.push(percent);
        }
        assert_eq!(seen, [Some(0), Some(1), Some(100)]);
    }
}
