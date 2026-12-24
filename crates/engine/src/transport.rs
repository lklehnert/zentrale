//! Synchronous adapter for the existing net/http transport. No borrowed
//! request data survives this call. The caller releases the owned reply once.
use crate::attachments::{self, Limit, Transfer};
use crate::http::{self, Body};
use crate::receipt::{self, Event, Receipt};
use crate::schedule::{Delivery, Inbox};
use std::ffi::CString;
use std::os::raw::c_char;
use std::path::Path;

#[repr(C)]
pub struct Text {
    ptr: *const u8,
    len: usize,
}

impl Text {
    fn reply(value: &'static str) -> Self {
        Self {
            ptr: if value.is_empty() {
                std::ptr::null()
            } else {
                value.as_ptr()
            },
            len: value.len(),
        }
    }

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

#[repr(C)]
struct Update {
    status: Text,
    delivered: bool,
    awaiting: bool,
}

#[no_mangle]
extern "C" fn zentrale_valid_id(id: Text) -> bool {
    attachments::valid_id(id.read().unwrap_or_default())
}

#[no_mangle]
extern "C" fn zentrale_queue_capacity() -> usize {
    receipt::CAPACITY
}

#[repr(C)]
struct Admission {
    status: Text,
    error: Text,
}

#[no_mangle]
extern "C" fn zentrale_admit(id: Text, mode: Text, prompt: Text, files: usize) -> Admission {
    let result = receipt::admit(
        id.read().unwrap_or_default(),
        mode.read().unwrap_or_default(),
        prompt.read().unwrap_or_default(),
        files,
    );
    match result {
        Ok(status) => Admission {
            status: Text::reply(status),
            error: Text::reply(""),
        },
        Err(error) => Admission {
            status: Text::reply(""),
            error: Text::reply(error),
        },
    }
}

#[no_mangle]
extern "C" fn zentrale_answer(status: Text, answer: Text) -> Text {
    let result = receipt::validate_answer(
        status.read().unwrap_or_default(),
        answer.read().unwrap_or_default(),
    );
    Text::reply(result.err().unwrap_or_default())
}

#[no_mangle]
extern "C" fn zentrale_transition(
    status: Text,
    delivered: bool,
    awaiting: bool,
    event: Event,
) -> Update {
    let state = Receipt {
        status: status.read().unwrap_or_default(),
        delivered,
        awaiting,
    };
    let next = state.change(event).unwrap_or_default();
    Update {
        status: Text::reply(next.status),
        delivered: next.delivered,
        awaiting: next.awaiting,
    }
}

#[no_mangle]
extern "C" fn zentrale_observe(inbox: &mut Inbox, status: Text, awaiting: bool) -> Delivery {
    inbox.observe(status.read().unwrap_or_default(), awaiting)
}
