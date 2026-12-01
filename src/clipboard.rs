use crate::state::Shared;
use anyhow::{Context, Result};
use arboard::{Clipboard, ImageData};
use crossbeam_channel::{Receiver, RecvTimeoutError};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::time::Duration;
use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;

const MAX_TEXT: usize = 2 * 1024 * 1024;
const MAX_IMAGE_PIXELS: usize = 24 * 1024 * 1024;
const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug)]
pub enum ClipboardCmd {
    Remote {
        text: Option<String>,
        image: Option<Vec<u8>>,
    },
    /// Files downloaded from the other PC, to paste with Ctrl+V.
    Files(Vec<std::path::PathBuf>),
}

pub fn start(shared: std::sync::Arc<Shared>, rx: Receiver<ClipboardCmd>) {
    std::thread::spawn(move || {
        let mut clipboard: Option<Clipboard> = None;
        let mut last_seq = unsafe { GetClipboardSequenceNumber() };
        let mut last_hash: Option<[u8; 32]> = None;
        let mut last_error = String::new();

        loop {
            if shared.exit.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(ClipboardCmd::Remote { text, image }) => {
                    if clipboard.is_none() {
                        clipboard = Clipboard::new().ok();
                    }
                    let Some(cb) = clipboard.as_mut() else {
                        continue;
                    };
                    let result = apply(cb, text, image);
                    match result {
                        Ok(hash) => {
                            last_hash = hash;
                            last_seq = unsafe { GetClipboardSequenceNumber() };
                            shared.log("Clipboard updated from peer");
                        }
                        Err(err) => shared.log(format!("Clipboard apply failed: {err:#}")),
                    }
                }
                Ok(ClipboardCmd::Files(paths)) => {
                    if clipboard.is_none() {
                        clipboard = Clipboard::new().ok();
                    }
                    let Some(cb) = clipboard.as_mut() else {
                        continue;
                    };
                    match cb.set().file_list(&paths) {
                        Ok(()) => {
                            last_hash = Some(files_hash(&paths));
                            last_seq = unsafe { GetClipboardSequenceNumber() };
                        }
                        Err(err) => shared.log(format!("Could not put the files on the clipboard: {err}")),
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {}
            }

            let (enabled, want_text, want_images, want_files) = {
                let cfg = shared.config.read().unwrap();
                (cfg.clipboard, cfg.clipboard_text, cfg.clipboard_images, cfg.clipboard_files)
            };
            let connected = shared.status.lock().unwrap().connected;
            if !enabled || !connected || !(want_text || want_images || want_files) {
                // Track changes while idle so the existing clipboard is not
                // replayed to the peer as soon as it connects.
                last_seq = unsafe { GetClipboardSequenceNumber() };
                continue;
            }

            if clipboard.is_none() {
                clipboard = Clipboard::new().ok();
                if clipboard.is_none() {
                    continue;
                }
            }

            let seq = unsafe { GetClipboardSequenceNumber() };
            if seq == last_seq {
                continue;
            }
            last_seq = seq;

            let Some(cb) = clipboard.as_mut() else {
                continue;
            };
            if want_files {
                match offer_files(cb, &shared, &mut last_hash) {
                    Ok(true) => continue,
                    Ok(false) => {}
                    Err(err) => {
                        shared.log(format!("Could not offer the copied files: {err:#}"));
                        continue;
                    }
                }
            }
            match read_and_send(cb, &shared, &mut last_hash, want_text, want_images) {
                Ok(()) => {
                    last_error.clear();
                }
                Err(err) => {
                    let text = format!("{err:#}");
                    if text != last_error {
                        shared.log(format!("Clipboard read failed: {text}"));
                        last_error = text;
                    }
                }
            }
        }
        shared.log("Clipboard monitor stopped");
    });
}

fn files_hash(paths: &[std::path::PathBuf]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"inputswitch-files");
    for path in paths {
        hasher.update(path.to_string_lossy().to_lowercase().as_bytes());
        hasher.update([0]);
    }
    hasher.finalize().into()
}

/// Offers files copied in Explorer to the other PC. True when the clipboard
/// held files.
fn offer_files(
    clipboard: &mut Clipboard,
    shared: &Shared,
    last_hash: &mut Option<[u8; 32]>,
) -> Result<bool> {
    let Ok(paths) = clipboard.get().file_list() else {
        return Ok(false);
    };
    if paths.is_empty() {
        return Ok(false);
    }
    let hash = files_hash(&paths);
    if last_hash.as_ref() == Some(&hash) {
        return Ok(true);
    }
    *last_hash = Some(hash);
    let (bytes, count) = crate::files::measure(&paths)?;
    let names: Vec<String> = paths
        .iter()
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    let offer = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1);
    *shared.file_offer.lock().unwrap() = Some(crate::files::Offer { id: offer, paths });
    let label = crate::files::describe(&names);
    if shared.net.send(crate::proto::Msg::FilesOffer {
        offer,
        names,
        count: count as u32,
        bytes,
    }) {
        shared.log(format!(
            "Offered {label} ({count} file(s), {}) to the other PC",
            crate::files::human_size(bytes)
        ));
    }
    Ok(true)
}

fn read_and_send(
    clipboard: &mut Clipboard,
    shared: &Shared,
    last_hash: &mut Option<[u8; 32]>,
    want_text: bool,
    want_images: bool,
) -> Result<()> {
    let text = if want_text {
        clipboard
            .get_text()
            .ok()
            .filter(|t| !t.is_empty() && t.len() <= MAX_TEXT)
    } else {
        None
    };
    let image = if want_images {
        clipboard.get_image().ok().and_then(encode_image)
    } else {
        None
    };
    if text.is_none() && image.is_none() {
        return Ok(());
    }

    let mut hasher = Sha256::new();
    hasher.update(b"inputswitch-clipboard");
    if let Some(text) = &text {
        hasher.update(b"text");
        hasher.update(text.as_bytes());
    }
    if let Some(image) = &image {
        hasher.update(b"image");
        hasher.update(image);
    }
    let hash: [u8; 32] = hasher.finalize().into();
    if last_hash.as_ref() == Some(&hash) {
        return Ok(());
    }
    *last_hash = Some(hash);

    if shared
        .net
        .send(crate::proto::Msg::Clipboard { text, image })
    {
        shared.log("Clipboard sent to peer");
    } else {
        shared.log("Clipboard not sent: peer is not connected");
    }
    Ok(())
}

fn apply(
    clipboard: &mut Clipboard,
    text: Option<String>,
    image: Option<Vec<u8>>,
) -> Result<Option<[u8; 32]>> {
    let mut hasher = Sha256::new();
    hasher.update(b"inputswitch-clipboard");
    if let Some(text) = text {
        if text.len() > MAX_TEXT {
            anyhow::bail!("text is too large");
        }
        hasher.update(b"text");
        hasher.update(text.as_bytes());
        clipboard.set_text(text).context("setting clipboard text")?;
        return Ok(Some(hasher.finalize().into()));
    }
    if let Some(png) = image {
        if png.len() > MAX_IMAGE_BYTES {
            anyhow::bail!("image is too large");
        }
        hasher.update(b"image");
        hasher.update(&png);
        let (width, height, rgba) = decode_image(&png)?;
        clipboard
            .set_image(ImageData {
                width,
                height,
                bytes: Cow::Owned(rgba),
            })
            .context("setting clipboard image")?;
        return Ok(Some(hasher.finalize().into()));
    }
    Ok(None)
}

fn encode_image(image: ImageData<'_>) -> Option<Vec<u8>> {
    if image.width == 0 || image.height == 0 {
        return None;
    }
    if image.width.saturating_mul(image.height) > MAX_IMAGE_PIXELS {
        return None;
    }
    let expected = image
        .width
        .checked_mul(image.height)
        .and_then(|pixels| pixels.checked_mul(4))?;
    if image.bytes.len() < expected {
        return None;
    }
    let mut output = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut output, image.width as u32, image.height as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&image.bytes).ok()?;
    }
    if output.len() > MAX_IMAGE_BYTES {
        None
    } else {
        Some(output)
    }
}

fn decode_image(png_bytes: &[u8]) -> Result<(usize, usize, Vec<u8>)> {
    let decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    let mut reader = decoder.read_info().context("decoding PNG header")?;
    let width = reader.info().width as usize;
    let height = reader.info().height as usize;
    if width == 0 || height == 0 {
        anyhow::bail!("image has no pixels");
    }
    if width
        .checked_mul(height)
        .map(|pixels| pixels > MAX_IMAGE_PIXELS)
        .unwrap_or(true)
    {
        anyhow::bail!("image dimensions are too large");
    }
    if reader.info().bit_depth != png::BitDepth::Eight {
        anyhow::bail!("only 8-bit PNG images are supported");
    }
    let buffer_size = reader.output_buffer_size();
    if buffer_size > MAX_IMAGE_PIXELS * 4 {
        anyhow::bail!("image data is too large");
    }
    let mut buffer = vec![0u8; buffer_size];
    let info = reader.next_frame(&mut buffer).context("decoding PNG")?;
    let data = &buffer[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(data.len() / 3 * 4);
            for px in data.chunks_exact(3) {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity(data.len() * 4);
            for &v in data {
                out.extend_from_slice(&[v, v, v, 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity(data.len() / 2 * 4);
            for px in data.chunks_exact(2) {
                out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
            out
        }
        _ => anyhow::bail!("unsupported PNG color type"),
    };
    Ok((info.width as usize, info.height as usize, rgba))
}
