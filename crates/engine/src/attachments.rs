//! Rules shared by the native service and the GPUI file picker.
pub const MAX_FILE: i64 = 25 * 1024 * 1024;
pub const MAX_TOTAL: i64 = 100 * 1024 * 1024;
pub const MAX_FILES: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub enum Limit {
    Allowed,
    Count,
    File,
    Total,
}

pub fn check(sizes: impl IntoIterator<Item = i64>) -> Limit {
    let mut total = 0;
    for (index, size) in sizes.into_iter().enumerate() {
        if index >= MAX_FILES {
            return Limit::Count;
        }
        if !(0..=MAX_FILE).contains(&size) {
            return Limit::File;
        }
        total += size;
        if total > MAX_TOTAL {
            return Limit::Total;
        }
    }
    Limit::Allowed
}

/// The agent and browser use the same mounted directory. Internal scratch
/// storage is masked in the guest and must stay hidden on host-side reads.
pub fn chat_path(path: &str) -> Option<&str> {
    let relative = path.strip_prefix("./").unwrap_or(path);
    if relative.is_empty()
        || relative.len() > 4096
        || relative.contains(['\\', '\0', '\r', '\n'])
        || relative.split('/').any(|p| matches!(p, "" | "." | ".."))
        || relative.split('/').next() == Some(".zentrale-tmp")
    {
        return None;
    }
    filename(relative.rsplit('/').next()?)?;
    Some(relative)
}

pub fn workspace_limit(preview: &str) -> i64 {
    match preview {
        "text" => 2 << 20,
        "gaeb" => 20 << 20,
        "pdf" => 32 << 20,
        "office" | "image" => MAX_FILE,
        // The relay's 64 MiB ceiling includes framing.
        _ => (64 << 20) - 4096,
    }
}

pub fn valid_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

/// Keep the original display name in the receipt. Only the staged file
/// needs an ASCII basename that is safe to use in the guest workspace.
pub fn filename(name: &str) -> Option<String> {
    if matches!(name, "" | "." | "..")
        || name.len() > 255
        || name.contains(['/', '\\', '\0', '\r', '\n'])
    {
        return None;
    }
    let mut output = if name.starts_with('.') {
        String::from("file-")
    } else {
        String::new()
    };
    output.extend(name.chars().take(200).map(|c| {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            c
        } else {
            '_'
        }
    }));
    Some(output)
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transfer {
    Upload,
    Download,
    Preview,
    Invalid,
    TooLarge,
    Missing,
}

/// Called after the host verifies ownership. Unknown-length bodies still
/// pass through the bounded reader and the size check before persistence.
pub fn request(id: &str, upload: bool, download: bool, chat: bool, size: i64) -> Transfer {
    let delivered = id.starts_with("delivered-");
    if upload {
        if size > MAX_FILE {
            return Transfer::TooLarge;
        }
        if delivered || !valid_id(id) {
            return Transfer::Invalid;
        }
        Transfer::Upload
    } else if !valid_id(id) || (delivered && !chat) {
        Transfer::Missing
    } else if download {
        Transfer::Download
    } else {
        Transfer::Preview
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_regular_workspace_paths_can_be_requested() {
        assert_eq!(
            super::chat_path("./docs/résultat #2.txt"),
            Some("docs/résultat #2.txt")
        );
        for bad in [
            "",
            "./",
            "/etc/passwd",
            "./../key",
            "dir//file",
            "dir/./file",
            "dir/../key",
            "./.zentrale-tmp/key",
            "bad\nname",
            "dir\\file",
            "file\0",
            "././key",
        ] {
            assert!(super::chat_path(bad).is_none());
        }
        assert!(super::chat_path(&"x".repeat(256)).is_none());
        assert_eq!(super::workspace_limit("pdf"), 32 << 20);
    }

    use super::*;
    #[test]
    fn exact_boundaries_and_partial_batches() {
        assert_eq!(check([0, MAX_FILE]), Limit::Allowed);
        assert_eq!(check([0; MAX_FILES]), Limit::Allowed);
        assert_eq!(check([0; MAX_FILES + 1]), Limit::Count);
        assert_eq!(check([0, -1]), Limit::File);
        assert_eq!(check([MAX_FILE + 1]), Limit::File);
        assert_eq!(check([MAX_FILE; 4]), Limit::Allowed);
        assert_eq!(
            check([MAX_FILE, MAX_FILE, MAX_FILE, MAX_FILE, 1]),
            Limit::Total
        );
    }
    #[test]
    fn filenames_keep_display_and_staging_separate() {
        for name in ["", ".", "..", "a/b", "a\\b", "a\0", "\nx", "a\r"] {
            assert!(filename(name).is_none());
        }
        assert_eq!(filename(".März 1.zip").as_deref(), Some("file-.M_rz_1.zip"));
        assert_eq!(filename(&"x".repeat(255)).unwrap().len(), 200);
        assert!(filename(&"ä".repeat(128)).is_none());
    }
    #[test]
    fn user_uploads_cannot_impersonate_generated_files() {
        use Transfer::*;
        assert_eq!(request("delivered-a", true, false, true, 0), Invalid);
        assert_eq!(request("delivered-a", false, true, false, 0), Missing);
        assert_eq!(request("delivered-a", false, true, true, 0), Download);
        assert_eq!(request("a", true, false, false, -1), Upload);
        assert_eq!(request("a", true, false, false, MAX_FILE + 1), TooLarge);
        assert_eq!(request("a", false, false, false, 0), Preview);
        assert_eq!(request("a/b", false, false, false, 0), Missing);
    }
}
