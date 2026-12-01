//! Copying files between the PCs through the clipboard.
//!
//! Copying files in Explorer on one PC offers them to the other PC (only
//! names and sizes travel over the input connection). The other PC then
//! downloads them over a separate encrypted connection to the pairing port,
//! so a large copy never delays mouse and keyboard input, saves them under
//! Downloads\InSwitch and puts them on its clipboard: Ctrl+V pastes them.

use crate::discovery::PAIR_PORT;
use crate::proto::CryptoSession;
use crate::state::Shared;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();

/// Gives the download threads access to the shared state.
pub fn init(shared: Arc<Shared>) {
    let _ = SHARED.set(shared);
}

/// Marks a file-transfer connection on the pairing port.
pub const MAGIC: [u8; 4] = *b"ISWF";
const CHUNK: usize = 256 * 1024;
const MAX_FILES: usize = 20_000;

/// Files this PC copied, waiting for the other PC to fetch them.
pub struct Offer {
    pub id: u64,
    pub paths: Vec<PathBuf>,
}

/// Progress of a download, shown in the settings window.
#[derive(Clone, Debug, Default)]
pub struct Transfer {
    pub from: String,
    pub label: String,
    pub done: u64,
    pub total: u64,
    pub finished: bool,
    pub error: Option<String>,
    pub folder: Option<PathBuf>,
}

#[derive(Serialize, Deserialize, Debug)]
enum FileMsg {
    Get { offer: u64 },
    Entry { path: String, size: u64, dir: bool },
    Data(Vec<u8>),
    End,
    Error(String),
}

/// Total size and number of files under `paths` (folders included), or an
/// error when there are too many files.
pub fn measure(paths: &[PathBuf]) -> Result<(u64, usize)> {
    let mut bytes = 0u64;
    let mut count = 0usize;
    let mut stack: Vec<PathBuf> = paths.to_vec();
    while let Some(path) = stack.pop() {
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            for entry in fs::read_dir(&path)? {
                stack.push(entry?.path());
            }
        } else if meta.is_file() {
            bytes += meta.len();
            count += 1;
        }
        if count > MAX_FILES {
            bail!("more than {MAX_FILES} files");
        }
    }
    Ok((bytes, count))
}

/// Short description such as "report.pdf and 3 more".
pub fn describe(names: &[String]) -> String {
    match names {
        [] => "files".into(),
        [one] => one.clone(),
        [first, rest @ ..] => format!("{first} and {} more", rest.len()),
    }
}

/// Where received files go: Downloads\InSwitch.
pub fn download_root() -> PathBuf {
    let base = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("Downloads").join("InSwitch")
}

// ---------------------------------------------------------------------------
// Sending side
// ---------------------------------------------------------------------------

/// Serves one download request that arrived on the pairing port (the magic
/// has already been read).
pub fn serve(shared: &Shared, mut stream: TcpStream) -> Result<()> {
    let cfg = shared.config.read().unwrap().clone();
    if !cfg.clipboard || !cfg.clipboard_files {
        bail!("file copy is turned off on this PC");
    }
    let ip = stream.peer_addr()?.ip();
    let name = crate::net::peer_name(shared, &cfg, ip);
    if !cfg.allows(ip, name.as_deref()) {
        bail!("{ip} is not allowed by Access control");
    }
    let mut session = crate::net::server_handshake(&stream, &cfg)?;
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    let FileMsg::Get { offer } = session.read(&mut stream)? else {
        bail!("unexpected request");
    };
    let paths = match shared.file_offer.lock().unwrap().as_ref() {
        Some(o) if o.id == offer => o.paths.clone(),
        _ => {
            let _ = session.write(&mut stream, &FileMsg::Error("those files are no longer on the clipboard".into()));
            bail!("requested files are no longer offered");
        }
    };
    let result = send_all(&mut session, &mut stream, &paths);
    if let Err(err) = &result {
        let _ = session.write(&mut stream, &FileMsg::Error(format!("{err:#}")));
    }
    result
}

fn send_all(session: &mut CryptoSession, stream: &mut TcpStream, paths: &[PathBuf]) -> Result<()> {
    for top in paths {
        let base = top.parent().map(Path::to_path_buf).unwrap_or_default();
        let mut stack = vec![top.clone()];
        while let Some(path) = stack.pop() {
            let rel = path
                .strip_prefix(&base)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let meta = fs::symlink_metadata(&path)?;
            if meta.is_dir() {
                session.write(stream, &FileMsg::Entry { path: rel, size: 0, dir: true })?;
                let mut children: Vec<PathBuf> = fs::read_dir(&path)?
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .collect();
                children.sort();
                children.reverse();
                stack.extend(children);
            } else if meta.is_file() {
                session.write(
                    stream,
                    &FileMsg::Entry {
                        path: rel,
                        size: meta.len(),
                        dir: false,
                    },
                )?;
                let mut file = File::open(&path).with_context(|| format!("opening {}", path.display()))?;
                let mut buf = vec![0u8; CHUNK];
                loop {
                    let n = file.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    session.write(stream, &FileMsg::Data(buf[..n].to_vec()))?;
                }
            }
        }
    }
    session.write(stream, &FileMsg::End)?;
    stream.flush()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Receiving side
// ---------------------------------------------------------------------------

/// The other PC copied files: download them in the background when file
/// copy is on and they are not too large.
pub fn on_offer(offer: u64, names: Vec<String>, count: u32, bytes: u64) {
    let Some(shared) = SHARED.get().cloned() else {
        return;
    };
    let cfg = shared.config.read().unwrap().clone();
    if !cfg.clipboard || !cfg.clipboard_files {
        return;
    }
    let label = describe(&names);
    let limit = cfg.file_copy_limit_mb as u64 * 1024 * 1024;
    if bytes > limit {
        shared.log(format!(
            "Not copying {label} ({}): larger than the {} MB limit on the Clipboard page",
            human_size(bytes),
            cfg.file_copy_limit_mb
        ));
        return;
    }
    let Some(ip) = *shared.peer_ip.lock().unwrap() else {
        return;
    };
    let from = cfg
        .paired
        .as_ref()
        .map(|p| p.name.clone())
        .unwrap_or_else(|| ip.to_string());
    *shared.transfer.lock().unwrap() = Some(Transfer {
        from: from.clone(),
        label: label.clone(),
        total: bytes,
        ..Default::default()
    });
    shared.log(format!("Copying {label} ({count} file(s), {}) from {from}", human_size(bytes)));
    std::thread::spawn(move || {
        let result = download(&shared, ip, offer, &from);
        let mut transfer = shared.transfer.lock().unwrap();
        let t = transfer.get_or_insert_with(Transfer::default);
        t.finished = true;
        match result {
            Ok((folder, items)) => {
                t.folder = Some(folder.clone());
                drop(transfer);
                shared.log(format!(
                    "Copied {label} from {from} to {}. Paste with Ctrl+V.",
                    folder.display()
                ));
                let _ = shared
                    .clipboard_tx
                    .try_send(crate::clipboard::ClipboardCmd::Files(items));
            }
            Err(err) => {
                t.error = Some(format!("{err:#}"));
                drop(transfer);
                shared.log(format!("Copying {label} from {from} failed: {err:#}"));
            }
        }
    });
}

fn download(shared: &Shared, ip: IpAddr, offer: u64, from: &str) -> Result<(PathBuf, Vec<PathBuf>)> {
    let cfg = shared.config.read().unwrap().clone();
    let mut stream = TcpStream::connect_timeout(&SocketAddr::new(ip, PAIR_PORT), Duration::from_secs(5))
        .context("connecting to the other PC")?;
    stream.set_nodelay(true).ok();
    stream.write_all(&MAGIC)?;
    let mut session = crate::net::client_handshake(&stream, &cfg)?;
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    session.write(&mut stream, &FileMsg::Get { offer })?;

    let stamp = crate::state::file_stamp();
    let safe_from: String = from
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' })
        .collect();
    let folder = download_root().join(format!("{safe_from} {stamp}"));
    fs::create_dir_all(&folder)?;

    let mut items: Vec<PathBuf> = Vec::new();
    let mut current: Option<(File, u64)> = None;
    loop {
        match session.read::<_, FileMsg>(&mut stream)? {
            FileMsg::Entry { path, size, dir } => {
                if let Some((_, left)) = &current {
                    if *left != 0 {
                        bail!("a file ended early");
                    }
                }
                let target = folder.join(safe_relative(&path)?);
                if !target.starts_with(&folder) {
                    bail!("unsafe file name {path}");
                }
                if target.parent() == Some(folder.as_path()) {
                    items.push(target.clone());
                }
                if dir {
                    fs::create_dir_all(&target)?;
                    current = None;
                } else {
                    if let Some(parent) = target.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    current = Some((File::create(&target)?, size));
                }
            }
            FileMsg::Data(bytes) => {
                let Some((file, left)) = current.as_mut() else {
                    bail!("data without a file");
                };
                if bytes.len() as u64 > *left {
                    bail!("more data than announced");
                }
                file.write_all(&bytes)?;
                *left -= bytes.len() as u64;
                if let Some(t) = shared.transfer.lock().unwrap().as_mut() {
                    t.done += bytes.len() as u64;
                }
            }
            FileMsg::End => break,
            FileMsg::Error(err) => bail!("the other PC reported: {err}"),
            FileMsg::Get { .. } => bail!("unexpected message"),
        }
    }
    if items.is_empty() {
        bail!("no files received");
    }
    Ok((folder, items))
}

/// A relative path from the other PC, reduced to plain names so it cannot
/// escape the download folder.
fn safe_relative(path: &str) -> Result<PathBuf> {
    let mut out = PathBuf::new();
    for part in Path::new(&path.replace('/', "\\")).components() {
        match part {
            Component::Normal(name) => {
                let name = name.to_string_lossy();
                let clean: String = name
                    .chars()
                    .map(|c| if "<>:\"|?*".contains(c) || c.is_control() { '_' } else { c })
                    .collect();
                out.push(clean);
            }
            Component::CurDir => {}
            _ => bail!("unsafe file name {path}"),
        }
    }
    if out.as_os_str().is_empty() {
        bail!("empty file name");
    }
    Ok(out)
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths_cannot_escape() {
        assert!(safe_relative("../x").is_err());
        assert!(safe_relative("C:/Windows/x").is_err());
        assert!(safe_relative("/abs").is_err());
        assert_eq!(
            safe_relative("folder/sub/a.txt").unwrap(),
            PathBuf::from("folder\\sub\\a.txt")
        );
        assert_eq!(safe_relative("we?ird.txt").unwrap(), PathBuf::from("we_ird.txt"));
    }

    #[test]
    fn sizes_and_labels() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(describe(&["a.txt".into(), "b".into(), "c".into()]), "a.txt and 2 more");
    }

    #[test]
    fn measures_files_in_folders() {
        let dir = std::env::temp_dir().join(format!("isw-files-{}", std::process::id()));
        let src = dir.join("src");
        fs::create_dir_all(src.join("docs")).unwrap();
        fs::write(src.join("docs").join("a.txt"), b"hello").unwrap();
        fs::write(src.join("big.bin"), vec![7u8; CHUNK + 10]).unwrap();
        let (bytes, count) = measure(&[src.join("docs"), src.join("big.bin")]).unwrap();
        assert_eq!((bytes, count), (5 + CHUNK as u64 + 10, 2));
        fs::remove_dir_all(&dir).ok();
    }
}
