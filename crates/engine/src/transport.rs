//! Synchronous adapter for the existing net/http transport. No borrowed
//! request data survives this call. The caller releases the owned reply once.
use crate::attachments::{self, Limit, Transfer};
use crate::http::{self, Body};
use std::ffi::CString;
use std::os::raw::c_char;
use std::path::Path;

#[repr(C)]
pub struct Text {
    ptr: *const u8,
    len: usize,
}

impl Text {
    fn read(&self) -> Option<&str> {
        if self.len == 0 {
            return Some("");
        }
        // SAFETY: Go keeps these strings live for the duration of this call.
        let bytes = unsafe { std::slice::from_raw_parts(self.ptr, self.len) };
        std::str::from_utf8(bytes).ok()
    }
}

#[repr(C)]
pub struct Reply {
    body: Body,
    office: bool,
    vary: bool,
    path: *mut c_char,
    policy: *mut c_char,
    cache: *mut c_char,
    mime: *mut c_char,
}

fn owned(s: &str) -> *mut c_char {
    CString::new(s).unwrap_or_default().into_raw()
}

#[no_mangle]
extern "C" fn zentrale_route(root: Text, path: Text, host: Text, encoding: Text) -> Reply {
    let (body, asset) = match (root.read(), path.read(), host.read()) {
        (Some(root), Some(path), Some(host)) if !root.is_empty() => {
            http::route(Path::new(root), path, host, encoding.read().unwrap_or(""))
        }
        _ => (Body::Missing, Default::default()),
    };
    Reply {
        body,
        office: asset.office,
        vary: asset.vary,
        path: owned(asset.path.to_str().unwrap_or("")),
        policy: owned(&asset.policy),
        cache: owned(asset.cache),
        mime: owned(asset.mime),
    }
}

#[no_mangle]
extern "C" fn zentrale_release(reply: Reply) {
    for s in [reply.path, reply.policy, reply.cache, reply.mime] {
        // SAFETY: all four strings were created by owned() in zentrale_route.
        unsafe { drop(CString::from_raw(s)) };
    }
}

#[no_mangle]
extern "C" fn zentrale_file_limit() -> i64 {
    attachments::MAX_FILE
}

#[no_mangle]
extern "C" fn zentrale_max_files() -> usize {
    attachments::MAX_FILES
}

#[no_mangle]
extern "C" fn zentrale_attachments(sizes: *const i64, count: usize) -> Limit {
    if count > attachments::MAX_FILES {
        return Limit::Count;
    }
    if count == 0 {
        return Limit::Allowed;
    }
    // SAFETY: the adapter borrows a contiguous slice of count int64s for this call.
    let sizes = unsafe { std::slice::from_raw_parts(sizes, count) };
    attachments::check(sizes.iter().copied())
}

#[no_mangle]
extern "C" fn zentrale_attachment(
    id: Text,
    upload: bool,
    download: bool,
    chat: bool,
    size: i64,
) -> Transfer {
    attachments::request(id.read().unwrap_or_default(), upload, download, chat, size)
}

#[no_mangle]
extern "C" fn zentrale_filename(name: Text) -> *mut c_char {
    match name.read().and_then(attachments::filename) {
        Some(name) => owned(&name),
        None => std::ptr::null_mut(),
    }
}

#[no_mangle]
extern "C" fn zentrale_free_string(s: *mut c_char) {
    // SAFETY: the adapter releases each non-null filename once.
    unsafe { drop(CString::from_raw(s)) };
}
