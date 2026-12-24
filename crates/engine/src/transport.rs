//! Synchronous adapter for the existing net/http transport. No borrowed
//! request data survives this call. The caller releases the owned reply once.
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
