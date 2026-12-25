//! Offline copy of Codex session state. The old volume can be mounted
//! read-only. Files on the new volume have independent inodes and locks.
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, ErrorKind};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

pub fn copy(source: &Path, target: &Path) -> io::Result<()> {
    match fs::symlink_metadata(source) {
        Ok(info) if info.is_dir() => copy_directory(source, target),
        Err(e) if e.kind() == ErrorKind::NotFound => File::open(target)?.sync_all(),
        Err(e) => Err(e),
        _ => Err(io::Error::other("invalid Codex history directory")),
    }
}

fn copy_directory(source: &Path, target: &Path) -> io::Result<()> {
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let src = entry.path();
        let dst = target.join(entry.file_name());
        if kind.is_dir() {
            DirBuilder::new().mode(0o700).create(&dst)?;
            copy_directory(&src, &dst)?;
        } else if kind.is_file() {
            copy_file(&src, &dst)?;
        } else if !kind.is_socket() && !(kind.is_symlink() && temporary_alias(&src)) {
            return Err(io::Error::other(
                "unexpected link or device in Codex history",
            ));
        }
    }
    File::open(target)?.sync_all()
}

pub fn copy_file(src: &Path, dst: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let before = fs::symlink_metadata(src)?;
    if !before.is_file() {
        return Err(io::Error::other("expected regular import file"));
    }
    let mut input = File::open(src)?;
    let info = input.metadata()?;
    if (info.dev(), info.ino()) != (before.dev(), before.ino()) {
        return Err(io::Error::other("source replaced during import"));
    }
    let mut output = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600 | (info.permissions().mode() & 0o100))
        .open(dst)?;
    if io::copy(&mut input, &mut output)? != info.len()
        || input.metadata()?.modified()? != info.modified()?
    {
        return Err(io::Error::other("source changed during import"));
    }
    output.sync_all()
}

// Active workers and unclean exits can leave command aliases in
// <home>/tmp/arg0-linux/codex-arg0XXXXXX/. Never read their targets.
fn temporary_alias(path: &Path) -> bool {
    let Some(dir) = path.parent() else {
        return false;
    };
    let Some(base) = dir.parent() else {
        return false;
    };
    base.ends_with("tmp/arg0-linux")
        && dir
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.starts_with("codex-arg0"))
        && matches!(
            path.file_name().and_then(|s| s.to_str()),
            Some("applypatch" | "apply_patch" | "codex-linux-sandbox")
        )
}
