//! Attachments: the files the user adds to a message (picked on the device through the shell's picker, read piece by
//! piece when the message is sent) and the files of a received message saved on the device through the shell's saver.
//! The app touches no file system itself: both go through hooks the shells install, as in the Drive app.

use std::sync::{Arc, Mutex};

/// Reads `(offset, length)` bytes of a picked file; fewer (or none) at the end of the file.
pub type Reader = Arc<dyn Fn(u64, usize) -> Result<Vec<u8>, String> + Send + Sync>;

/// A file the user picked on the device.
#[derive(Clone)]
pub struct PickedFile {
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub read: Reader,
}

/// Two picked files are the same when their name, type and size are (the reader is a closure).
impl PartialEq for PickedFile {
    fn eq(&self, other: &Self) -> bool {
        (&self.name, &self.mime, self.size) == (&other.name, &other.mime, other.size)
    }
}
impl Eq for PickedFile {}

impl std::fmt::Debug for PickedFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PickedFile").field("name", &self.name).field("size", &self.size).finish_non_exhaustive()
    }
}

/// The most files on one message, and the most bytes they may weigh together (the module refuses a larger message).
pub const MAX_FILES: usize = 10;
pub const MAX_TOTAL_BYTES: u64 = 20 * 1024 * 1024;

/// What the shell offers to let the user pick files: called by the "Joindre un fichier" button; the shell then calls
/// [`crate::add_attachments`] with what was picked.
pub type PickerHook = fn();
/// What the shell offers to save a downloaded file on the device: `(name, mime type, bytes)`, returning where it went
/// or why it failed.
pub type SaveHook = fn(&str, &str, &[u8]) -> Result<String, String>;

static PICKER: Mutex<Option<PickerHook>> = Mutex::new(None);
static SAVE_HOOK: Mutex<Option<SaveHook>> = Mutex::new(None);

/// Install the OS-specific file picker (the shell's, once it has one).
pub fn set_picker(hook: PickerHook) {
    if let Ok(mut p) = PICKER.lock() {
        *p = Some(hook);
    }
}

/// Install the OS-specific saver (the shell's, once it has one).
pub fn set_save_hook(hook: SaveHook) {
    if let Ok(mut h) = SAVE_HOOK.lock() {
        *h = Some(hook);
    }
}

/// Open the picker if the shell installed one; `false` otherwise.
pub fn open_picker() -> bool {
    let hook = PICKER.lock().ok().and_then(|p| *p);
    hook.map(|h| h()).is_some()
}

/// Save a downloaded file through the installed hook, as the line the reader shows.
pub fn save(name: &str, mime: &str, bytes: &[u8]) -> String {
    let hook = SAVE_HOOK.lock().ok().and_then(|h| *h);
    match hook {
        Some(h) => match h(name, mime, bytes) {
            Ok(place) => format!("Enregistré : {place}"),
            Err(why) => format!("Enregistrement impossible : {why}"),
        },
        None => "L'enregistrement sur l'appareil n'est pas encore disponible dans cette version.".to_string(),
    }
}

/// Read a whole picked file, a piece at a time.
pub fn read_all(file: &PickedFile) -> Result<Vec<u8>, String> {
    const CHUNK: usize = 256 * 1024;
    let mut out = Vec::with_capacity(usize::try_from(file.size.min(MAX_TOTAL_BYTES)).unwrap_or(0));
    loop {
        let piece = (file.read)(out.len() as u64, CHUNK)?;
        if piece.is_empty() {
            break;
        }
        out.extend_from_slice(&piece);
        if out.len() as u64 > MAX_TOTAL_BYTES {
            return Err(format!("« {} » est trop volumineux.", file.name));
        }
    }
    Ok(out)
}

/// Standard base64 (with padding), what the module's send reads an attachment's content as.
pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard_vectors() {
        for (raw, enc) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(raw.as_bytes()), enc);
        }
        assert_eq!(base64(&[0xff, 0xfe, 0xfd]), "//79");
    }

    #[test]
    fn a_file_is_read_in_pieces_until_it_ends_and_a_huge_one_is_refused() {
        let data: Vec<u8> = (0..600_000u32).map(|i| (i % 251) as u8).collect();
        let d = data.clone();
        let file = PickedFile {
            name: "a.bin".into(),
            mime: String::new(),
            size: data.len() as u64,
            read: Arc::new(move |off, len| {
                let off = off as usize;
                Ok(d.get(off..).map(|r| r[..r.len().min(len)].to_vec()).unwrap_or_default())
            }),
        };
        assert_eq!(read_all(&file).unwrap(), data);
        let endless = PickedFile { name: "x".into(), mime: String::new(), size: 1, read: Arc::new(|_, len| Ok(vec![0; len])) };
        assert!(read_all(&endless).is_err());
        let broken = PickedFile { name: "x".into(), mime: String::new(), size: 1, read: Arc::new(|_, _| Err("disque".into())) };
        assert_eq!(read_all(&broken), Err("disque".to_string()));
    }
}
