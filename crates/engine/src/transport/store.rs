//! The host holds the instance lock across each call. Secret bytes cross
//! as length-delimited buffers and never pass through JSON or C strings.
use super::{owned, Text};
use crate::storage::{
    credentials::Resource,
    database::{self, Result},
    Store,
};
use std::{ffi::c_char, path::Path, ptr};
use zeroize::Zeroize;

#[no_mangle]
extern "C" fn zentrale_database_prepare(
    path: Text,
    temporary: bool,
    handle: &mut *mut Store,
) -> *mut c_char {
    let path = Path::new(path.read().unwrap_or_default());
    match database::prepare(path).and_then(|db| Store::new(db, path, temporary)) {
        Ok(db) => {
            *handle = Box::into_raw(Box::new(db));
            ptr::null_mut()
        }
        Err(e) => owned(&e.to_string()),
    }
}

#[no_mangle]
extern "C" fn zentrale_database_close(handle: *mut Store) {
    if !handle.is_null() {
        // SAFETY: prepare transfers ownership. The host closes once, after
        // all calls under the same lock have returned.
        unsafe { drop(Box::from_raw(handle)) }
    }
}

#[repr(C)]
struct NativeBytes {
    data: *mut u8,
    len: usize,
    error: *mut c_char,
}

fn reply(result: Result<Option<Vec<u8>>>) -> NativeBytes {
    let mut out = NativeBytes {
        data: ptr::null_mut(),
        len: 0,
        error: ptr::null_mut(),
    };
    match result {
        Ok(None) => (),
        Ok(Some(mut bytes)) => {
            out.len = bytes.len();
            // An empty value is still a found record. Return a real address
            // across the C boundary, never Rust's dangling empty-slice pointer.
            if bytes.is_empty() {
                bytes.push(0);
            }
            out.data = Box::into_raw(bytes.into_boxed_slice()).cast();
        }
        Err(e) => out.error = owned(&e.to_string()),
    }
    out
}

#[no_mangle]
extern "C" fn zentrale_release_bytes(secret: NativeBytes) {
    if !secret.data.is_null() {
        // SAFETY: the host returns the original pair once after copying.
        let mut bytes = unsafe {
            Box::from_raw(ptr::slice_from_raw_parts_mut(
                secret.data,
                secret.len.max(1),
            ))
        };
        bytes.zeroize();
    }
    super::zentrale_free(secret.error)
}

#[no_mangle]
extern "C" fn zentrale_secret(db: &mut Store, name: Text) -> NativeBytes {
    reply(
        name.read()
            .ok_or_else(|| "invalid credential name".into())
            .and_then(|s| db.read(s)),
    )
}

#[no_mangle]
extern "C" fn zentrale_signing_key(db: &mut Store) -> NativeBytes {
    reply(db.signing_key().map(Some))
}

#[no_mangle]
extern "C" fn zentrale_identity(db: &mut Store, id: &mut *mut c_char) -> NativeBytes {
    reply(db.identity().map(|(key, value)| {
        *id = owned(&key);
        Some(value)
    }))
}

#[no_mangle]
extern "C" fn zentrale_agent_key(
    db: &mut Store,
    id: Text,
    compatible: bool,
    data: *const u8,
    len: usize,
) -> NativeBytes {
    let input = Text { ptr: data, len };
    reply(
        id.read()
            .ok_or_else(|| "invalid agent identity".into())
            .and_then(|s| db.agent_key(s, compatible, input.bytes())),
    )
}

#[no_mangle]
extern "C" fn zentrale_secret_change(
    db: &mut Store,
    delete: bool,
    name: Text,
    ptr: *const u8,
    len: usize,
    kind: Text,
    id: Text,
    parent: Text,
    data: Text,
    created: Text,
) -> *mut c_char {
    let [Some(name), Some(kind), Some(id), Some(parent), Some(data), Some(created)] =
        [&name, &kind, &id, &parent, &data, &created].map(Text::read)
    else {
        return owned("invalid credential resource");
    };
    let input = Text { ptr, len };
    db.change(
        name,
        (!delete).then(|| input.bytes()),
        Resource {
            kind,
            id,
            parent,
            data,
            created,
        },
    )
    .err()
    .map_or(ptr::null_mut(), |e| owned(&e.to_string()))
}

#[no_mangle]
extern "C" fn zentrale_enqueue(
    db: &mut Store,
    actor: Text,
    raw: Text,
    created: Text,
    available: bool,
    fresh: &mut bool,
) -> NativeBytes {
    reply((|| {
        let (data, accepted) = db.enqueue(
            actor.read().ok_or("invalid account")?,
            raw.read().ok_or("invalid input")?,
            created.read().ok_or("invalid creation time")?,
            available,
        )?;
        *fresh = accepted;
        Ok(Some(data))
    })())
}

#[no_mangle]
extern "C" fn zentrale_input_files(
    db: &Store,
    agent: Text,
    project: Text,
    ids: Text,
) -> NativeBytes {
    reply((|| {
        db.input_files(
            agent.read().ok_or("invalid agent")?,
            project.read().ok_or("invalid workspace")?,
            ids.read().ok_or("invalid attachment IDs")?,
        )
        .map(Some)
    })())
}
