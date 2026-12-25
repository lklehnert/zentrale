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

    fn bytes(&self) -> &[u8] {
        if self.len == 0 {
            return &[];
        }
        // SAFETY: Go keeps these strings live for the duration of this call.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }

    pub(crate) fn read(&self) -> Option<&str> {
        std::str::from_utf8(self.bytes()).ok()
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
extern "C" fn zentrale_goal_id(thread: Text, created: i64, objective: Text) -> *mut c_char {
    owned(&crate::goal::id(
        thread.read().unwrap_or_default(),
        created,
        objective.read().unwrap_or_default(),
    ))
}

#[no_mangle]
extern "C" fn zentrale_goal(goal: Text, event: Text, arg: Text, now: Text) -> *mut c_char {
    let parse = |s: Text| s.read().and_then(|v| serde_json::from_str(v).ok());
    let result = match (parse(goal), event.read(), parse(arg), now.read()) {
        (Some(goal), Some(event), Some(arg), Some(now)) => {
            crate::goal::change(goal, event, arg, now)
        }
        _ => Err("invalid goal action"),
    };
    match result {
        Ok(v) if v.is_null() => std::ptr::null_mut(),
        Ok(v) => owned(&v.to_string()),
        Err(error) => owned(error),
    }
}

#[no_mangle]
extern "C" fn zentrale_git(
    kind: Text,
    user: Text,
    op: Text,
    reference: Text,
    input: Text,
    page: u32,
    raw: Text,
) -> *mut c_char {
    let args = [&kind, &user, &op, &reference, &input, &raw].map(Text::read);
    let response = match args {
        [Some(kind), Some(user), Some(op), Some(reference), Some(input), Some(raw)] => {
            crate::forge::step(kind, user, op, reference, input, page, raw)
        }
        _ => Err("invalid UTF-8"),
    };
    owned(
        &response
            .unwrap_or_else(|e| serde_json::json!({"error":e}))
            .to_string(),
    )
}

#[no_mangle]
extern "C" fn zentrale_recall(entries: Text, window: usize) -> *mut c_char {
    entries
        .read()
        .and_then(|data| crate::memory::recall(data, window))
        .map_or(std::ptr::null_mut(), |s| owned(&s))
}

#[no_mangle]
extern "C" fn zentrale_memory(
    entries: Text,
    enabled: bool,
    action: Text,
    id: Text,
    text: Text,
    agent: bool,
    receipt: Text,
    new_id: Text,
    now: Text,
) -> *mut c_char {
    fn parse(s: &Text) -> Result<&str, &'static str> {
        s.read().ok_or("invalid UTF-8")
    }
    let result = (|| {
        crate::memory::edit(
            parse(&entries)?,
            enabled,
            crate::memory::Edit {
                action: parse(&action)?,
                id: parse(&id)?,
                text: parse(&text)?,
                receipt: agent.then_some(parse(&receipt)?),
                new_id: parse(&new_id)?,
                now: parse(&now)?,
            },
        )
    })();
    owned(
        &result
            .unwrap_or_else(|error| serde_json::json!({"error":error}))
            .to_string(),
    )
}

#[no_mangle]
extern "C" fn zentrale_username(raw: Text) -> *mut c_char {
    crate::config::username(raw.read().unwrap_or_default())
        .map_or(std::ptr::null_mut(), |s| owned(&s))
}

#[no_mangle]
extern "C" fn zentrale_oidc_name(name: Text, username: Text, fallback: Text) -> *mut c_char {
    owned(
        [name.read(), username.read()]
            .into_iter()
            .flatten()
            .find_map(crate::config::display_name)
            .unwrap_or_else(|| fallback.read().unwrap_or_default()),
    )
}

#[no_mangle]
extern "C" fn zentrale_account(
    raw: Text,
    oidc: bool,
    subject: Text,
    password_bytes: usize,
    failure: &mut *mut c_char,
) -> *mut c_char {
    let result = (|| {
        let mut user: serde_json::Value =
            serde_json::from_slice(raw.bytes()).map_err(|_| "invalid account")?;
        crate::config::account(
            &mut user,
            oidc,
            subject.read().ok_or("invalid OpenID Connect subject")?,
            password_bytes,
        )?;
        Ok::<_, &str>(user)
    })();
    match result {
        Ok(user) => owned(&user.to_string()),
        Err(error) => {
            *failure = owned(error);
            std::ptr::null_mut()
        }
    }
}

#[no_mangle]
extern "C" fn zentrale_password_hash(password: Text, salt: &[u8; 16]) -> *mut c_char {
    crate::password::hash(password.bytes(), salt).map_or(std::ptr::null_mut(), |s| owned(&s))
}

#[no_mangle]
extern "C" fn zentrale_password_valid(encoded: Text) -> bool {
    encoded
        .read()
        .and_then(crate::password::Record::parse)
        .is_some()
}

#[no_mangle]
extern "C" fn zentrale_password_verify(encoded: Text, password: Text) -> bool {
    encoded
        .read()
        .and_then(crate::password::Record::parse)
        .is_some_and(|record| record.verify(password.bytes()))
}

#[no_mangle]
extern "C" fn zentrale_session_ttl(oidc: bool) -> i64 {
    crate::session::lifetime(oidc)
}

// Go supplies fixed-size arrays for this call only. Never transfer key
// ownership or retain the buffers when returning to the request host.
#[no_mangle]
extern "C" fn zentrale_session_issue(
    key: &[u8; 32],
    nonce: &[u8; 32],
    subject: Text,
    now: i64,
    oidc: bool,
) -> *mut c_char {
    subject
        .read()
        .and_then(|id| crate::session::issue(key, nonce, id, now, oidc))
        .map_or(std::ptr::null_mut(), |token| owned(&token))
}

#[no_mangle]
extern "C" fn zentrale_session_subject(key: &[u8; 32], token: Text, now: i64) -> *mut c_char {
    token
        .read()
        .and_then(|token| crate::session::subject(key, token, now))
        .map_or(std::ptr::null_mut(), |id| owned(&id))
}

#[no_mangle]
extern "C" fn zentrale_endpoint(method: Text, path: Text, oidc: bool) -> Text {
    Text::reply(match (method.read(), path.read()) {
        (Some(method), Some(path)) => http::endpoint(method, path, oidc),
        _ => "missing",
    })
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
        zentrale_free(s);
    }
}

#[no_mangle]
extern "C" fn zentrale_private_input(
    id: Text,
    text: Text,
    name: Text,
    size: i64,
    queued: usize,
    bytes: i64,
) -> bool {
    let (Some(id), Some(text), Some(name)) = (id.read(), text.read(), name.read()) else {
        return false;
    };
    receipt::admit_private(id, text, name, size, queued, bytes)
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
extern "C" fn zentrale_workspace_limit(preview: Text) -> i64 {
    attachments::workspace_limit(preview.read().unwrap_or_default())
}

#[no_mangle]
extern "C" fn zentrale_chat_path(path: Text) -> *mut c_char {
    path.read()
        .and_then(attachments::chat_path)
        .map_or(std::ptr::null_mut(), owned)
}

#[no_mangle]
extern "C" fn zentrale_filename(name: Text) -> *mut c_char {
    match name.read().and_then(attachments::filename) {
        Some(name) => owned(&name),
        None => std::ptr::null_mut(),
    }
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

// Only the typed resource at this boundary is serialized. No credentials,
// connection handles or unrelated configuration are passed to the validator.
#[no_mangle]
extern "C" fn zentrale_resource_id(id: Text) -> bool {
    crate::config::valid_id(id.read().unwrap_or_default())
}

#[no_mangle]
extern "C" fn zentrale_sandbox(chat: Text, operation: Text, helper: Text) -> *mut c_char {
    let plan = (|| crate::sandbox::guest(chat.read()?, operation.read()?, helper.read()?))();
    plan.map_or(std::ptr::null_mut(), |p| owned(&p.to_string()))
}

#[no_mangle]
extern "C" fn zentrale_check(kind: Text, data: Text) -> *mut c_char {
    use crate::config;
    let result = (|| -> Result<(), String> {
        let data = data.read().ok_or("invalid UTF-8")?;
        let kind = kind.read().ok_or("invalid check")?;
        if kind == "root" {
            config::workspace_root(data)?;
            return Ok(());
        }
        let v = serde_json::from_str(data).map_err(|e| e.to_string())?;
        match kind {
            "machine" | "member" => config::machine(&v, kind == "machine").map_err(|(_, why)| why),
            "sandbox" => config::sandbox(&v).map_err(|(_, why)| why),
            "pool" => config::pool(&v),
            "storage" => config::storage(&v),
            _ => Err("unknown configuration check".into()),
        }
    })();
    match result {
        Ok(()) => std::ptr::null_mut(),
        Err(e) => owned(&e),
    }
}

#[no_mangle]
extern "C" fn zentrale_free(data: *mut c_char) {
    if !data.is_null() {
        // SAFETY: the caller returns a string allocated by owned() exactly once.
        unsafe { drop(CString::from_raw(data)) }
    }
}

#[repr(C)]
pub struct ChatResult {
    status: u16,
    body: *mut c_char,
    tool: *mut c_char,
}

fn chat_result(result: Result<String, crate::chat::Failure>) -> ChatResult {
    match result {
        Ok(body) => ChatResult {
            status: 200,
            body: CString::new(body).unwrap_or_default().into_raw(),
            tool: std::ptr::null_mut(),
        },
        Err(e) => ChatResult {
            status: e.status,
            body: owned(e.message),
            tool: e.tool.as_deref().map_or(std::ptr::null_mut(), owned),
        },
    }
}

#[no_mangle]
extern "C" fn zentrale_tool_request(
    server: Text,
    catalog: Text,
    version: Text,
    body: Text,
) -> ChatResult {
    use crate::mcp::Action;
    match crate::mcp::dispatch(
        server.read().unwrap_or_default(),
        catalog.read().unwrap_or_default(),
        version.read().unwrap_or("invalid"),
        body.read().unwrap_or_default(),
    ) {
        Action::Reply(status, body) => ChatResult {
            status,
            body: owned(&body),
            tool: std::ptr::null_mut(),
        },
        Action::Call(name, body) => ChatResult {
            status: 200,
            body: owned(&body),
            tool: owned(&name),
        },
    }
}

#[no_mangle]
extern "C" fn zentrale_tool_result(id: Text, result: Text, failed: bool) -> *mut c_char {
    owned(&crate::mcp::result(
        id.read().unwrap_or_default(),
        result.read().unwrap_or_default(),
        failed,
    ))
}

#[no_mangle]
extern "C" fn zentrale_chat_request(
    raw: Text,
    main: Text,
    reviewer: Text,
    side: bool,
) -> ChatResult {
    chat_result(crate::chat::request(
        raw.read().unwrap_or_default(),
        main.read().unwrap_or_default(),
        reviewer.read().unwrap_or_default(),
        side,
    ))
}

#[no_mangle]
extern "C" fn zentrale_chat_response(
    model: Text,
    data: Text,
    tools: Text,
    id: Text,
    stream: bool,
) -> ChatResult {
    chat_result(crate::chat::response(
        model.read().unwrap_or_default(),
        data.read().unwrap_or_default(),
        tools.read().unwrap_or_default(),
        id.read().unwrap_or_default(),
        stream,
    ))
}

#[no_mangle]
extern "C" fn zentrale_base() -> Text {
    Text::reply(crate::instructions::BASE)
}

#[no_mangle]
extern "C" fn zentrale_guidance(
    names: Text,
    private: bool,
    mail: bool,
    web: bool,
    configured: bool,
) -> *mut c_char {
    owned(&crate::instructions::guidance(
        names.read().unwrap_or(""),
        private,
        mail,
        web,
        configured,
    ))
}

#[repr(C)]
pub struct ProviderDefaults {
    auth: Text,
    billing: Text,
    url: Text,
    error: Text,
}

#[no_mangle]
extern "C" fn zentrale_provider_defaults(
    kind: Text,
    auth: Text,
    billing: Text,
    transport: Text,
    url: Text,
    client: Text,
    project: Text,
    has_tokens: bool,
) -> ProviderDefaults {
    use crate::provider::{defaults, Settings};
    let read = || {
        Some(Settings {
            kind: kind.read()?,
            auth: auth.read()?,
            billing: billing.read()?,
            transport: transport.read()?,
            url: url.read()?,
            client: client.read()?,
            project: project.read()?,
            has_tokens,
        })
    };
    let (a, b, u, e) = match read()
        .ok_or("invalid provider settings")
        .and_then(|v| defaults(&v))
    {
        Ok(d) => (d.auth, d.billing, d.url, ""),
        Err(e) => ("", "", "", e),
    };
    ProviderDefaults {
        auth: Text::reply(a),
        billing: Text::reply(b),
        url: Text::reply(u),
        error: Text::reply(e),
    }
}

#[no_mangle]
extern "C" fn zentrale_provider_transport(kind: Text) -> u8 {
    use crate::provider::{profile, Transport};
    match kind.read().and_then(profile).map(|p| p.transport) {
        Some(Transport::Chat) => 1,
        Some(Transport::Encrypted) => 2,
        _ => 0,
    }
}

#[no_mangle]
extern "C" fn zentrale_confidential_host(host: Text) -> bool {
    host.read().is_none_or(crate::provider::confidential)
}

#[no_mangle]
extern "C" fn zentrale_target(user: Text, admin: bool, granted: bool, owner: Text) -> bool {
    matches!((user.read(), owner.read()),(Some(user),Some(owner)) if crate::access::target(user,admin,granted,owner))
}

#[no_mangle]
extern "C" fn zentrale_repositories(
    old: Text,
    url: Text,
    remove: bool,
    writable: bool,
) -> *mut c_char {
    old.read()
        .zip(url.read())
        .and_then(|(old, url)| crate::access::repositories(old, url, remove, writable))
        .map_or(std::ptr::null_mut(), |s| owned(&s))
}

#[no_mangle]
extern "C" fn zentrale_inferred(kind: Text, model: Text) -> Text {
    Text::reply(crate::effort::inferred(
        kind.read().unwrap_or_default(),
        model.read().unwrap_or_default(),
    ))
}

#[no_mangle]
extern "C" fn zentrale_effort(
    kind: Text,
    model: Text,
    levels: Text,
    requested: Text,
    reviewer: bool,
) -> Text {
    let (Some(kind), Some(model), Some(levels), Some(requested)) =
        (kind.read(), model.read(), levels.read(), requested.read())
    else {
        return Text::reply("default");
    };
    Text::reply(crate::effort::resolve(
        kind, model, levels, requested, reviewer,
    ))
}

#[no_mangle]
extern "C" fn zentrale_select_effort(
    kind: Text,
    model: Text,
    levels: Text,
    requested: Text,
    initial: Text,
    released: bool,
    reviewer: bool,
    error: &mut Text,
) -> Text {
    let result = crate::effort::select(
        kind.read().unwrap_or_default(),
        model.read().unwrap_or_default(),
        levels.read().unwrap_or_default(),
        requested.read().unwrap_or("invalid"),
        released.then(|| initial.read().unwrap_or_default()),
        reviewer,
    );
    Text::reply(result.unwrap_or_else(|message| {
        *error = Text::reply(message);
        ""
    }))
}

#[no_mangle]
extern "C" fn zentrale_level(level: Text) -> bool {
    level
        .read()
        .is_some_and(|s| crate::effort::LEVELS.contains(&s))
}

use crate::import::Import;

#[no_mangle]
extern "C" fn zentrale_import_begin(
    source: Text,
    target: Text,
    nonce: Text,
    sqlite: i32,
    handle: &mut *mut Import,
) -> *mut c_char {
    *handle = std::ptr::null_mut();
    let prepare = || {
        let [Some(src), Some(dst), Some(id)] = [&source, &target, &nonce].map(Text::read) else {
            return Err(std::io::Error::other("invalid import path"));
        };
        let stage = Import::begin(src, dst, id)?;
        let paths = stage.paths(sqlite != 0)?;
        Ok((stage, paths))
    };
    match prepare() {
        Ok((stage, paths)) => {
            *handle = Box::into_raw(Box::new(stage));
            owned(&paths)
        }
        Err(e) => owned(&e.to_string()),
    }
}

fn file_error(result: std::io::Result<()>) -> *mut c_char {
    result
        .err()
        .map_or(std::ptr::null_mut(), |e| owned(&e.to_string()))
}

#[no_mangle]
extern "C" fn zentrale_import_sessions(stage: &mut Import) -> *mut c_char {
    file_error(stage.sessions())
}

#[no_mangle]
extern "C" fn zentrale_import_publish(stage: &mut Import, key: i32) -> *mut c_char {
    file_error(stage.publish(key != 0))
}

#[no_mangle]
extern "C" fn zentrale_import_free(stage: *mut Import) {
    if !stage.is_null() {
        // SAFETY: begin hands the host exclusive ownership until its one deferred free.
        unsafe {
            drop(Box::from_raw(stage));
        }
    }
}

#[no_mangle]
extern "C" fn zentrale_storage() -> *mut c_char {
    owned(&crate::storage::schema().to_string())
}

#[cfg(any(test, feature = "host"))]
#[no_mangle]
extern "C" fn zentrale_database_prepare(path: Text) -> *mut c_char {
    match crate::storage::database::prepare(Path::new(path.read().unwrap_or_default())) {
        Ok(()) => std::ptr::null_mut(),
        Err(e) => owned(&e.to_string()),
    }
}

#[cfg(any(test, feature = "host"))]
#[no_mangle]
extern "C" fn zentrale_import_cancel(stage: &Import) {
    stage.cancel()
}

#[cfg(any(test, feature = "host"))]
#[no_mangle]
extern "C" fn zentrale_import_data(
    stage: &Import,
    source: Text,
    counts: &mut *mut c_char,
) -> *mut c_char {
    let Some(source) = source.read() else {
        return owned("invalid source path");
    };
    match stage.migrate(source) {
        Ok(value) => {
            *counts = owned(&value);
            std::ptr::null_mut()
        }
        Err(e) => owned(&e.to_string()),
    }
}

#[no_mangle]
extern "C" fn zentrale_model_policy(
    rows: Text,
    revision: i32,
    count: usize,
    failure: &mut *mut c_char,
) -> *mut c_char {
    match crate::models::publish(rows.read().unwrap_or_default(), revision, count) {
        Ok(value) => owned(&value),
        Err(error) => {
            *failure = owned(&error);
            std::ptr::null_mut()
        }
    }
}

#[no_mangle]
extern "C" fn zentrale_humanizer(text: Text, context: Text, question: Text, denial: Text) -> u8 {
    match (text.read(), context.read(), question.read(), denial.read()) {
        (Some(t), Some(c), Some(q), Some(d)) => crate::humanizer::decide(t, c, q, d) as u8,
        _ => crate::humanizer::Decision::Withhold as u8,
    }
}

#[no_mangle]
extern "C" fn zentrale_git_path(path: Text) -> bool {
    path.read().is_some_and(crate::access::git_path)
}

#[no_mangle]
extern "C" fn zentrale_review(request: Text, writable: bool) -> *mut c_char {
    let Some(value) = request.read().and_then(|v| serde_json::from_str(v).ok()) else {
        return owned("invalid Git request");
    };
    crate::access::review(&value, writable)
        .err()
        .map_or(std::ptr::null_mut(), owned)
}

use crate::{inference::Protocol, stream::Stream};
#[no_mangle]
extern "C" fn zentrale_inference(protocol: Text, operation: Text, raw: Text) -> *mut c_char {
    let Some(protocol) = protocol.read().and_then(Protocol::parse) else {
        return std::ptr::null_mut();
    };
    let Some(data) = raw.read().and_then(|s| serde_json::from_str(s).ok()) else {
        return std::ptr::null_mut();
    };
    let result = match operation.read() {
        Some("request") => protocol.request(&data),
        Some("usage") => protocol.usage(&data),
        Some("reply") => protocol
            .reply(&data)
            .unwrap_or_else(|e| serde_json::json!({"error":e})),
        _ => return std::ptr::null_mut(),
    };
    owned(&result.to_string())
}

#[no_mangle]
extern "C" fn zentrale_stream_new() -> *mut Stream {
    Box::into_raw(Box::default())
}
#[no_mangle]
extern "C" fn zentrale_stream_free(stream: *mut Stream) {
    // SAFETY: ReadStream defers a single release of its private handle.
    if !stream.is_null() {
        unsafe {
            drop(Box::from_raw(stream));
        }
    }
}
#[no_mangle]
extern "C" fn zentrale_stream_line(
    stream: *mut Stream,
    protocol: Text,
    line: Text,
    eof: bool,
) -> *mut c_char {
    // SAFETY: one synchronous scanner owns the stream until its deferred free.
    let (Some(stream), Some(protocol), Some(line)) =
        (unsafe { stream.as_mut() }, protocol.read(), line.read())
    else {
        return owned(r#"{"error":"invalid provider stream event"}"#);
    };
    let line = (!eof).then_some(line);
    let response = if protocol == "gradio" {
        stream.gradio(line)
    } else if let Some(protocol) = Protocol::parse(protocol) {
        stream.line(protocol, line)
    } else {
        return owned(r#"{"error":"unknown provider stream"}"#);
    };
    response.map_or(std::ptr::null_mut(), |v| owned(&v.to_string()))
}

#[no_mangle]
extern "C" fn zentrale_hosted_kind(kind: Text) -> bool {
    kind.read().is_some_and(crate::provider::hosted)
}

#[no_mangle]
extern "C" fn zentrale_hosted_slug(raw: Text) -> bool {
    raw.read().is_some_and(crate::hosted::slug)
}

#[no_mangle]
extern "C" fn zentrale_destination(operation: Text, first: Text, second: Text) -> *mut c_char {
    use crate::hosted;
    let reply = match (operation.read(), first.read(), second.read()) {
        (Some("space"), Some(a), Some(b)) => hosted::space(a, b),
        (Some("endpoint"), Some(a), Some(b)) => hosted::endpoint(a, b),
        (Some("target"), Some(a), Some(b)) => hosted::target(a, b),
        _ => Err("invalid inference destination"),
    };
    owned(
        &reply
            .unwrap_or_else(|error| serde_json::json!({"error":error}))
            .to_string(),
    )
}

#[no_mangle]
extern "C" fn zentrale_result(payload: Text, credential: Text, modal: bool) -> *mut c_char {
    let Some((payload, key)) = payload.read().zip(credential.read()) else {
        return std::ptr::null_mut();
    };
    crate::hosted::redact(payload, key, modal).map_or(std::ptr::null_mut(), |v| owned(&v))
}

#[no_mangle]
extern "C" fn zentrale_activity(raw: Text, agent: Text, id: Text, done: bool) -> *mut c_char {
    let (Some(raw), Some(agent), Some(id)) = (raw.read(), agent.read(), id.read()) else {
        return std::ptr::null_mut();
    };
    crate::activity::message(raw, agent, id, done)
        .map_or(std::ptr::null_mut(), |m| owned(&m.to_string()))
}

#[no_mangle]
extern "C" fn zentrale_side(parent: Text, cwd: Text, data: Text, limit: usize) -> *mut c_char {
    let (Some(parent), Some(cwd), Some(data)) = (parent.read(), cwd.read(), data.read()) else {
        return std::ptr::null_mut();
    };
    crate::seed::side(parent, cwd, data, limit)
        .map_or(std::ptr::null_mut(), |v| owned(&v.to_string()))
}

#[no_mangle]
extern "C" fn zentrale_seed(data: Text, summary: Text, limit: usize) -> *mut c_char {
    let (Some(data), Some(summary)) = (data.read(), summary.read()) else {
        return std::ptr::null_mut();
    };
    crate::seed::seed(data, summary, limit).map_or(std::ptr::null_mut(), |s| owned(&s))
}

#[no_mangle]
extern "C" fn zentrale_outbound(
    raw: Text,
    provider: Text,
    model: Text,
    effort: Text,
    search: bool,
    web: bool,
    no_tools: bool,
) -> *mut c_char {
    let (Some(raw), Some(provider), Some(model), Some(effort)) =
        (raw.read(), provider.read(), model.read(), effort.read())
    else {
        return std::ptr::null_mut();
    };
    crate::outbound::prepare(raw, provider, model, effort, search, web, no_tools)
        .map_or(std::ptr::null_mut(), |body| owned(&body))
}

#[no_mangle]
extern "C" fn zentrale_provider_route(
    kind: Text,
    url: Text,
    auth: Text,
    web: bool,
    has_key: bool,
) -> crate::outbound::Route {
    let (Some(kind), Some(url), Some(auth)) = (kind.read(), url.read(), auth.read()) else {
        return Default::default();
    };
    crate::outbound::route(kind, url, auth, web, has_key)
}

#[no_mangle]
extern "C" fn zentrale_catalog(
    kind: Text,
    auth: Text,
    account: Text,
    raw: Text,
    initial: bool,
) -> *mut c_char {
    let (Some(k), Some(a), Some(id), Some(s)) =
        (kind.read(), auth.read(), account.read(), raw.read())
    else {
        return std::ptr::null_mut();
    };
    crate::catalog::page(k, a, id, s, initial).map_or(std::ptr::null_mut(), |value| owned(&value))
}
