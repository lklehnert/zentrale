//! One preview policy for files on disk, uploads and delivered attachments.
use crate::conversation::Attachment;
use std::{collections::HashMap, sync::LazyLock};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Preview {
    Image(&'static str),
    Text,
    Markdown,
    Code(&'static str),
    Pdf,
    Gaeb,
    Office(&'static str),
}

pub fn office_editor(name: &str) -> Option<&'static str> {
    match name.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "doc" | "docx" => Some("documenteditor"),
        "xls" | "xlsx" => Some("spreadsheeteditor"),
        "ppt" | "pptx" => Some("presentationeditor"),
        _ => None,
    }
}

static SYNTAX: LazyLock<HashMap<&str, &str>> =
    LazyLock::new(|| serde_json::from_str(include_str!("syntax.json")).unwrap());

fn source(name: &str, ext: &str, mime: &str) -> Option<&'static str> {
    if let Some(language) = SYNTAX.get(ext) {
        return Some(language);
    }
    if name == "dockerfile" || name.starts_with("dockerfile.") {
        return Some("dockerfile");
    }
    if matches!(name, "makefile" | "gnumakefile") {
        return Some("makefile");
    }
    if name == ".env" || name.starts_with(".env.") {
        return Some("ini");
    }
    if let Some(("text" | "application", ty)) = mime.split_once('/') {
        let ty = ty.strip_prefix("x-").unwrap_or(ty);
        if let Some(lang) = [
            "css",
            "html",
            "javascript",
            "json",
            "php",
            "python",
            "ruby",
            "sql",
            "typescript",
            "xml",
            "yaml",
        ]
        .into_iter()
        .find(|s| *s == ty)
        {
            return Some(lang);
        }
    }
    const OTHER_SOURCE: &str = concat!(
        "asm bat bicep clj cljs cmd coffee csx cxx dart dockerfile ex exs fs fsx hbs hcl hh hs hxx jl jsonl m ml ",
        "pas pl pm properties proto ps1 psm1 pug rkt scala sol svelte tcl tex tf tfvars twig vb vue xhtml xsl zig ",
        "gitignore gitconfig gitmodules gitattributes editorconfig"
    );
    if matches!(name, ".bashrc" | ".zshrc" | "gemfile" | "rakefile")
        || OTHER_SOURCE.split_whitespace().any(|e| e == ext)
    {
        return Some("");
    }
    SYNTAX.values().copied().find(|s| *s == name)
}

impl Preview {
    pub fn workspace(name: &str) -> Option<Self> {
        // Only the workspace endpoint infers images from the path. Attachments
        // need a detected raster type before we can use the image URL.
        let mime = match name
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .as_deref()
        {
            Some("png") => "image/png",
            Some("jpg" | "jpeg") => "image/jpeg",
            Some("gif") => "image/gif",
            Some("webp") => "image/webp",
            _ => "",
        };
        Attachment::kind(name, mime, false)
    }

    pub fn request(self) -> &'static str {
        match self {
            Self::Image(_) => "image",
            Self::Office(_) => "office",
            Self::Pdf => "pdf",
            Self::Gaeb => "gaeb",
            Self::Code(_) | Self::Text | Self::Markdown => "text",
        }
    }
}

impl Attachment {
    pub fn preview(&self, private: bool) -> Option<Preview> {
        Self::kind(&self.name, &self.mime_type, private)
    }
    pub fn kind(name: &str, mime: &str, private: bool) -> Option<Preview> {
        use Preview::*;
        let mime = mime.split(';').next()?.trim().to_ascii_lowercase();
        let lower = name.to_ascii_lowercase();
        let ext = lower.rsplit_once('.').map_or("", |(_, ext)| ext);
        match mime.as_str() {
            "image/png" => Some(Image("image/png")),
            "image/jpeg" => Some(Image("image/jpeg")),
            "image/gif" => Some(Image("image/gif")),
            "image/webp" => Some(Image("image/webp")),
            mime if crate::gaeb::matches(name, mime) => Some(Gaeb),
            // No viewer history, active markup, nested requests or editor state.
            mime if private => (mime.starts_with("text/")
                || matches!(
                    mime,
                    "application/json" | "application/xml" | "image/svg+xml"
                ))
            .then_some(Text),
            "application/pdf" => Some(Pdf),
            _ if ext == "pdf" => Some(Pdf),
            "text/markdown" => Some(Markdown),
            _ if matches!(ext, "md" | "markdown" | "mdown") => Some(Markdown),
            mime => office_editor(name)
                .map(Office)
                .or_else(|| source(&lower, ext, mime).map(Code))
                .or_else(|| {
                    (mime.starts_with("text/")
                        || mime == "image/svg+xml"
                        || matches!(ext, "txt" | "log" | "csv" | "tsv" | "rst")
                        || matches!(lower.as_str(), "readme" | "license"))
                    .then_some(Text)
                }),
        }
    }
}

// A generic XML file can be a bill or source code. Never infer the
// document type from a nested element, a comment or a quoted value.
pub fn gaeb_root(bytes: &[u8]) -> bool {
    let start = &bytes[..bytes.len().min(4096)];
    let prefix = String::from_utf8_lossy(start.strip_prefix(b"\xef\xbb\xbf").unwrap_or(start));
    let mut xml = prefix.as_ref();
    loop {
        xml = xml.trim_start();
        let end = if xml.starts_with("<!--") {
            "-->"
        } else if xml.starts_with("<?") {
            "?>"
        } else {
            break;
        };
        let Some((_, rest)) = xml.split_once(end) else {
            return false;
        };
        xml = rest;
    }
    let Some(tag) = xml
        .strip_prefix('<')
        .and_then(|s| s.split_once([' ', '\n', '\r', '\t', '/', '>']).map(|p| p.0))
    else {
        return false;
    };
    tag == "GAEB"
        || tag.strip_suffix(":GAEB").is_some_and(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recognize_source_files_drafts_and_generic_xml() {
        assert_eq!(Preview::workspace("Beispiel.D86"), Some(Preview::Gaeb));
        for phase in ["81", "82", "83"] {
            for prefix in ["D", "P", "X"] {
                assert_eq!(
                    Attachment::kind(&format!("a.{prefix}{phase}"), "text/plain", false),
                    Some(Preview::Gaeb)
                );
            }
        }
        assert!(gaeb_root(
            br#"<?xml version="1.0"?><GAEB xmlns="http://www.gaeb.de/GAEB_DA_XML/DA82/3.3">"#
        ));
        assert!(gaeb_root(
            br#"<!-- source --><g:GAEB xmlns:g="urn:example"/>"#
        ));
        assert!(!gaeb_root(b"<!-- <GAEB> --><config><GAEB/></config>"));
        assert!(gaeb_root(format!("<GAEB>{}", "€".repeat(1500)).as_bytes()));
        assert!(!gaeb_root(b"<!DOCTYPE GAEB><GAEB>"));
        assert!(matches!(
            Preview::workspace("settings.xml"),
            Some(Preview::Code("xml"))
        ));
        assert_eq!(
            Attachment::kind("export.xml", "application/vnd.gaeb+xml", false),
            Some(Preview::Gaeb)
        );
        for name in [
            "root.zig",
            "x.tex",
            "app.dart",
            "Dockerfile.dev",
            "hello.pyw",
            "index.mts",
            "invoice.fsx",
            ".env.example",
        ] {
            assert!(
                matches!(Preview::workspace(name), Some(Preview::Code(_))),
                "{name}"
            );
        }
        for (name, preview) in [
            ("report.PDF", Preview::Pdf),
            ("terms.mdown", Preview::Markdown),
        ] {
            assert_eq!(Attachment::kind(name, "", false), Some(preview));
            assert_eq!(
                Attachment::kind(name, "application/octet-stream", true),
                None
            );
        }
        assert_eq!(
            Attachment::kind("file.md", "text/markdown", true),
            Some(Preview::Text)
        );
        assert_eq!(Attachment::kind("file.webp", "", false), None);
        assert_eq!(
            Preview::workspace("file.webp"),
            Some(Preview::Image("image/webp"))
        );
        assert_eq!(Preview::Markdown.request(), "text");
    }
}
