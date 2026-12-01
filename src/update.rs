//! Checks GitHub Releases for a newer InSwitch and installs it.
//!
//! The latest release is found from the redirect of
//! `<repo>/releases/latest` (no API token or rate limit), and the installer
//! is the release asset `InSwitch-Setup.exe`. Windows' own curl.exe does the
//! HTTPS requests, so no extra TLS code ships in the app.

use crate::state::Shared;
use anyhow::{bail, Context, Result};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// GitHub repository, from `repository` in Cargo.toml.
pub const REPO_URL: &str = env!("CARGO_PKG_REPOSITORY");
pub const ASSET: &str = "InSwitch-Setup.exe";
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);

#[derive(Clone, Debug, Default)]
pub struct UpdateState {
    pub checking: bool,
    /// A newer release: (version, tag).
    pub available: Option<(String, String)>,
    /// The last check finished without finding a newer version.
    pub up_to_date: bool,
    pub error: Option<String>,
    pub installing: bool,
    pub last_check: Option<Instant>,
}

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn configured() -> bool {
    REPO_URL.starts_with("https://github.com/")
}

/// Numeric parts of a version such as "1.2.10" or "v1.2.10-beta".
fn parse(version: &str) -> Vec<u64> {
    version
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['.', '-', '+'])
        .map_while(|part| part.parse().ok())
        .collect()
}

pub fn is_newer(candidate: &str, than: &str) -> bool {
    let (a, b) = (parse(candidate), parse(than));
    if a.is_empty() {
        return false;
    }
    let len = a.len().max(b.len());
    let pad = |v: &[u64]| -> Vec<u64> {
        let mut v = v.to_vec();
        v.resize(len, 0);
        v
    };
    pad(&a) > pad(&b)
}

fn curl(args: &[&str]) -> Result<String> {
    use std::os::windows::process::CommandExt;
    let system = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let out = std::process::Command::new(system.join("System32").join("curl.exe"))
        .args(args)
        .creation_flags(0x0800_0000)
        .output()
        .context("running curl.exe")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!(if err.is_empty() {
            "no connection to GitHub".to_string()
        } else {
            err.trim_start_matches("curl: ").to_string()
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The latest release's tag, or None when nothing is published yet.
fn latest_tag() -> Result<Option<String>> {
    let url = format!("{REPO_URL}/releases/latest");
    let reply = curl(&["-sS", "--max-time", "20", "-o", "NUL", "-w", "%{http_code} %{redirect_url}", &url])?;
    let (code, target) = reply.trim().split_once(' ').unwrap_or((reply.trim(), ""));
    if code == "404" {
        bail!("no public release found on GitHub yet");
    }
    Ok(target
        .trim()
        .rsplit_once("/releases/tag/")
        .map(|(_, tag)| tag.to_string())
        .filter(|tag| !tag.is_empty()))
}

/// Checks for a newer version and records the result.
pub fn check(shared: &Shared, manual: bool) {
    if !configured() {
        return;
    }
    shared.update.lock().unwrap().checking = true;
    let result = latest_tag();
    let mut state = shared.update.lock().unwrap();
    state.checking = false;
    state.last_check = Some(Instant::now());
    match result {
        Ok(Some(tag)) if is_newer(&tag, current()) => {
            let version = tag.trim_start_matches(['v', 'V']).to_string();
            if state.available.as_ref().map(|(v, _)| v != &version).unwrap_or(true) {
                shared.log(format!("InSwitch {version} is available (this is {})", current()));
            }
            state.available = Some((version, tag));
            state.up_to_date = false;
            state.error = None;
        }
        Ok(_) => {
            state.available = None;
            state.up_to_date = true;
            state.error = None;
        }
        Err(err) => {
            if manual {
                shared.log(format!("Update check failed: {err:#}"));
            }
            state.error = Some(format!("{err:#}"));
        }
    }
}

/// Checks in the background, now.
pub fn check_now(shared: Arc<Shared>) {
    std::thread::spawn(move || check(&shared, true));
}

/// Checks shortly after start and then every few hours, when turned on.
pub fn start(shared: Arc<Shared>) {
    if !configured() {
        return;
    }
    std::thread::spawn(move || {
        let mut next = Instant::now() + Duration::from_secs(20);
        while !shared.exit.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_secs(5));
            if Instant::now() < next {
                continue;
            }
            next = Instant::now() + CHECK_EVERY;
            if shared.config.read().map(|c| c.check_updates).unwrap_or(false) {
                check(&shared, false);
            }
        }
    });
}

/// Page of the release, for "What's new".
pub fn release_page(tag: &str) -> String {
    format!("{REPO_URL}/releases/tag/{tag}")
}

/// Downloads the installer of the available release and runs it; InSwitch
/// exits so the installer can replace it, and the installer starts it again.
pub fn install(shared: Arc<Shared>) {
    let Some((version, tag)) = shared.update.lock().unwrap().available.clone() else {
        return;
    };
    {
        let mut state = shared.update.lock().unwrap();
        if state.installing {
            return;
        }
        state.installing = true;
        state.error = None;
    }
    std::thread::spawn(move || {
        let result = download_and_run(&shared, &version, &tag);
        let mut state = shared.update.lock().unwrap();
        state.installing = false;
        match result {
            Ok(()) => {
                drop(state);
                shared.log(format!("Installing InSwitch {version}; InSwitch restarts when it is done"));
                shared.request_exit();
                crate::ui::request_exit();
                crate::force_exit_after(Duration::from_millis(1500));
            }
            Err(err) => {
                state.error = Some(format!("{err:#}"));
                drop(state);
                shared.log(format!("Update to {version} failed: {err:#}"));
            }
        }
    });
}

fn download_and_run(shared: &Shared, version: &str, tag: &str) -> Result<()> {
    let path = std::env::temp_dir().join(format!("InSwitch-Setup-{version}.exe"));
    let url = format!("{REPO_URL}/releases/download/{tag}/{ASSET}");
    shared.log(format!("Downloading {url}"));
    let path_text = path.to_string_lossy().to_string();
    curl(&["-sSfL", "--max-time", "600", "-o", &path_text, &url])
        .context("downloading the installer")?;
    let bytes = std::fs::read(&path).context("reading the downloaded installer")?;
    if bytes.len() < 256 * 1024 || !bytes.starts_with(b"MZ") {
        let _ = std::fs::remove_file(&path);
        bail!("the download is not an installer; check that the release has {ASSET}");
    }
    if !crate::platform::run_elevated(
        &path,
        "/SILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS",
    ) {
        bail!("Windows did not allow the installer to run");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically() {
        assert!(is_newer("v0.2.0", "0.1.9"));
        assert!(is_newer("0.1.10", "0.1.9"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("0.1", "0.1.0"));
        assert!(!is_newer("latest", "0.1.0"));
        assert!(is_newer("v1.2.0-beta", "1.1.5"));
    }
}
