//! Model output only. Archive entries are inline text, never filesystem paths to read.
use flate2::{Compression, write::DeflateEncoder};
use serde::Deserialize;
use std::{collections::HashSet, io::Write};
use zentrale_engine::attachments;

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

fn valid(name: &str) -> bool {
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
