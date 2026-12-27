//! Deliver inline model output or read a file in the leased guest.
use flate2::{Compression, write::DeflateEncoder};
use serde::Deserialize;
use std::{
    collections::HashSet,
    ffi::CString,
    io::{Read, Write},
    os::fd::{AsRawFd, FromRawFd},
};
use zentrale_engine::attachments;

pub const LIMIT: usize = attachments::MAX_FILE as usize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    content: String,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Delivery {
    Text(Entry),
    Archive { name: String, files: Vec<Entry> },
}

pub struct File {
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceFile {
    pub name: String,
    path: String,
}

impl WorkspaceFile {
    pub fn parse(arguments: &str) -> Option<Self> {
        let mut file: Self = serde_json::from_str(arguments).ok()?;
        if !valid(&file.name) {
            return None;
        }
        file.path = attachments::chat_path(&file.path)?.to_owned();
        Some(file)
    }

    pub fn read(&self) -> Option<Vec<u8>> {
        // Worker startup sets the current directory to the guest's workspace.
        // Walk from that open directory so symlink changes cannot redirect an
        // earlier component, and use nonblocking open to reject FIFOs.
        let mut file = std::fs::File::open(".").ok()?;
        let mut components = self.path.split('/').peekable();
        while let Some(component) = components.next() {
            let component = CString::new(component).ok()?;
            let mut flags = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK;
            if components.peek().is_some() {
                flags |= libc::O_DIRECTORY;
            }
            // SAFETY: the name is a single NUL-terminated component, the
            // parent is open and a successful call owns a fresh descriptor.
            let fd = unsafe { libc::openat(file.as_raw_fd(), component.as_ptr(), flags) };
            if fd < 0 {
                return None;
            }
            file = unsafe { std::fs::File::from_raw_fd(fd) };
        }
        let info = file.metadata().ok()?;
        if !info.is_file() || info.len() > LIMIT as u64 {
            return None;
        }
        let mut bytes = Vec::new();
        file.take(LIMIT as u64 + 1).read_to_end(&mut bytes).ok()?;
        (bytes.len() <= LIMIT).then_some(bytes)
    }
}

pub(super) fn valid(name: &str) -> bool {
    attachments::filename(name).is_some()
        && !name.chars().any(char::is_control)
        && name.trim() == name
        && !name.ends_with('.')
        && !name.contains(':')
}

impl File {
    pub fn parse(arguments: &str) -> Option<Self> {
        let zip = |name: &str| name.to_ascii_lowercase().ends_with(".zip");
        let (name, bytes) = match serde_json::from_str(arguments).ok()? {
            Delivery::Text(Entry { name, content }) if !zip(&name) && !content.contains('\0') => {
                (name, content.into_bytes())
            }
            Delivery::Archive { name, files } if zip(&name) => (name, archive(files)?),
            _ => return None,
        };
        valid(&name).then_some(Self { name, bytes })
    }
}

fn archive(files: Vec<Entry>) -> Option<Vec<u8>> {
    if !(1..=64).contains(&files.len()) {
        return None;
    }
    let names: HashSet<_> = files.iter().map(|file| file.name.to_lowercase()).collect();
    if names.len() != files.len()
        || names.iter().any(|name| {
            name.len() > 255
                || !name.split('/').all(valid)
                || name
                    .match_indices('/')
                    .any(|(i, _)| names.contains(&name[..i]))
        })
    {
        return None;
    }

    let mut zip = rawzip::ZipArchiveWriter::new(Vec::new());
    for file in files {
        if file.content.contains('\0') {
            return None;
        }
        let (mut entry, config) = zip
            .new_file(file.name.as_str())
            .compression_method(rawzip::CompressionMethod::DEFLATE)
            .start()
            .ok()?;
        let mut writer = config.wrap(DeflateEncoder::new(&mut entry, Compression::fast()));
        writer.write_all(file.content.as_bytes()).ok()?;
        let (encoder, descriptor) = writer.finish().ok()?;
        encoder.finish().ok()?;
        entry.finish(descriptor).ok()?;
    }
    zip.finish().ok()
}
