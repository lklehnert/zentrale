//! Configuration rules shared by the native server and the browser. The
//! server supplies typed resources after GraphQL or strict YAML decoding.
use serde_json::Value;
use std::collections::HashSet;

type Check = Result<(), String>;

pub const MAX_PASSWORD_BYTES: usize = 1024;

pub fn valid_password(bytes: usize) -> bool {
    (10..=MAX_PASSWORD_BYTES).contains(&bytes)
}

pub fn valid_id(id: &str) -> bool {
    (1..=80).contains(&id.len())
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

pub const USERNAME_ERROR: &str =
    "username must contain 1–64 letters, numbers, dots, dashes or underscores, starting with a letter or number";
pub const PASSWORD_ERROR: &str = "password must contain 10–1024 bytes";

pub fn username(raw: &str) -> Result<String, &'static str> {
    // Preserve the single-codepoint Unicode lowercase mapping used during enrollment.
    let id: String = raw
        .trim()
        .chars()
        .take(65)
        .filter_map(|c| c.to_lowercase().next())
        .collect();
    (id.len() <= 64 && valid_id(&id))
        .then_some(id)
        .ok_or(USERNAME_ERROR)
}

fn printable(value: &str, limit: usize) -> bool {
    !value.is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
}
pub fn display_name(raw: &str) -> Option<&str> {
    let name = raw.trim();
    printable(name, 256).then_some(name)
}

// Only public profile fields and the password byte count cross this boundary.
pub fn account(
    user: &mut Value,
    oidc: bool,
    subject: &str,
    password_bytes: usize,
) -> Result<(), &'static str> {
    let creating = text(user, "id").is_empty();
    let id = username(text(user, "username"))?;
    let name = text(user, "name").trim();
    user["name"] = if name.is_empty() {
        id.clone()
    } else {
        display_name(name).ok_or("invalid display name")?.to_owned()
    }
    .into();
    user["username"] = id.into();
    match text(user, "role") {
        "" => user["role"] = "user".into(),
        "admin" | "user" => (),
        _ => return Err("invalid account role"),
    }
    if !user["monthlyTokenLimit"].as_i64().is_some_and(|n| n >= 0)
        || !user["monthlyCostLimit"]
            .as_f64()
            .is_some_and(|n| n.is_finite() && n >= 0.0)
    {
        return Err("limits must be nonnegative finite numbers");
    }
    if oidc {
        if password_bytes != 0 || (!creating && !subject.is_empty()) {
            return Err("the OpenID Connect identity cannot be changed");
        }
        if creating && !printable(subject, 255) {
            return Err("a valid OpenID Connect subject is required");
        }
    } else if !subject.is_empty() {
        return Err("OpenID Connect is not configured");
    } else if (creating || password_bytes != 0) && !valid_password(password_bytes) {
        return Err(PASSWORD_ERROR);
    }
    Ok(())
}

fn list<'a>(v: &'a Value, key: &str) -> Result<&'a [Value], String> {
    match &v[key] {
        Value::Array(values) => Ok(values),
        Value::Null => Ok(&[]),
        _ => Err(format!("{key} must be a list")),
    }
}

fn control(s: &str) -> bool {
    s.contains(['\0', '\r', '\n'])
}

// Paths belong to the remote Unix host. Resolve components lexically so
// e.g. /srv/jobs/../../etc cannot bypass the system directory check.
pub fn workspace_root(root: &str) -> Result<&str, &'static str> {
    const INVALID: &str =
        "workspace root must be an absolute directory other than / or a directory below ~/";
    if control(root) {
        return Err("workspace root contains invalid characters");
    }
    let home = root.starts_with("~/");
    if !home && !root.starts_with('/') {
        return Err(INVALID);
    }
    let mut parts = Vec::new();
    for part in root.split('/').skip(1) {
        match part {
            "" | "." => (),
            ".." => {
                if parts.pop().is_none() && home {
                    return Err(INVALID);
                }
            }
            _ => parts.push(part),
        }
    }
    let first = *parts.first().ok_or(INVALID)?;
    Ok(if home { "~" } else { first })
}

pub fn storage(v: &Value) -> Check {
    let volumes = list(v, "storage")?;
    let quota = list(v, "quotaCommand")?;
    if volumes.len() > 8 || quota.len() > 16 {
        return Err(
            "storage permits at most 8 volumes and quota_command at most 16 arguments".into(),
        );
    }
    let mut seen = HashSet::new();
    for volume in volumes {
        let id = text(volume, "id");
        let desc = text(volume, "description");
        if desc.len() > 2000 || desc.contains('\0') {
            return Err("storage description must be at most 2000 bytes without NUL".into());
        }
        if !valid_id(id) || !seen.insert(id) {
            return Err("storage requires unique valid volume ids".into());
        }
        let base = workspace_root(text(volume, "path"))
            .map_err(|why| format!("storage {id} path: {why}"))?;
        if matches!(
            base,
            "proc" | "sys" | "dev" | "run" | "etc" | "usr" | "boot"
        ) {
            return Err(format!("storage {id} cannot use system filesystems"));
        }
    }
    for (i, arg) in quota.iter().enumerate() {
        let arg = arg.as_str().unwrap_or_default();
        if arg.is_empty() || arg.len() > 4096 || control(arg) {
            return Err("invalid quota_command argument".into());
        }
        if i == 0 && !arg.starts_with('/') {
            return Err("quota_command must start with an absolute executable path".into());
        }
    }
    Ok(())
}

fn pci(s: &str) -> bool {
    s.len() == 12
        && s.bytes().enumerate().all(|(i, c)| match i {
            4 | 7 => c == b':',
            10 => c == b'.',
            8 => matches!(c, b'0' | b'1'),
            11 => matches!(c, b'0'..=b'7'),
            _ => c.is_ascii_digit() || matches!(c, b'a'..=b'f'),
        })
}

fn mode(s: &str) -> bool {
    matches!(s, "auto" | "microvm" | "bwrap" | "none")
}

// Keep the affected input separate from the human-readable explanation.
type FieldCheck = Result<(), (&'static str, String)>;

pub fn wants_gpu(v: &Value) -> Result<bool, (&'static str, String)> {
    let devices = list(v, "gpuDevices").map_err(|why| ("gpuDevices", why))?;
    let properties = list(v, "properties").map_err(|why| ("properties", why))?;
    Ok(!devices.is_empty()
        || properties.iter().any(|s| {
            s.as_str()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("gpu"))
        }))
}

pub fn sandbox(v: &Value) -> FieldCheck {
    storage(v).map_err(|why| ("storage", why))?;
    let runner = text(v, "microVMCommand");
    let sandbox = text(v, "sandbox");
    let managed = matches!(sandbox, "auto" | "microvm");
    if !list(v, "storage")
        .map_err(|why| ("storage", why))?
        .is_empty()
        && (!managed || !runner.is_empty())
    {
        return Err((
            "sandbox",
            "storage requires the built-in managed VM with sandbox auto or microvm".into(),
        ));
    }
    if !runner.is_empty() && !runner.starts_with('/') {
        return Err((
            "microVMCommand",
            "microvm_command must be an absolute path when supplied".into(),
        ));
    }
    let devices = list(v, "gpuDevices").map_err(|why| ("gpuDevices", why))?;
    if devices.len() > 16 {
        return Err((
            "gpuDevices",
            "gpu_devices accepts at most 16 PCI functions".into(),
        ));
    }
    let mut seen = HashSet::new();
    for device in devices {
        let device = device.as_str().unwrap_or_default();
        if !pci(device) || !seen.insert(device) {
            return Err((
                "gpuDevices",
                "gpu_devices must contain unique PCI addresses such as 0000:01:00.0".into(),
            ));
        }
    }
    let gpu = wants_gpu(v)?;
    if gpu && !managed {
        return Err((
            "sandbox",
            "GPU access requires sandbox auto or microvm".into(),
        ));
    }
    if gpu && !runner.is_empty() {
        return Err((
            "microVMCommand",
            "GPU access requires the built-in VM runner".into(),
        ));
    }
    if !mode(sandbox) {
        return Err((
            "sandbox",
            "sandbox must be auto, microvm, bwrap or none".into(),
        ));
    }
    Ok(())
}

pub fn machine(v: &Value, require_key: bool) -> FieldCheck {
    let jump = v["jumpHostOnly"] == true;
    let root = text(v, "workspaceRoot");
    if !jump && !root.is_empty() {
        workspace_root(root).map_err(|why| ("workspaceRoot", why.into()))?;
    }
    if !valid_id(text(v, "id")) {
        return Err((
            "id",
            "machine id must contain 1–80 letters, digits, dots, underscores or hyphens".into(),
        ));
    }
    for field in ["name", "host", "user"] {
        if text(v, field).trim().is_empty() {
            return Err((field, format!("machine {field} is required")));
        }
    }
    if require_key && v["keyId"].as_i64().unwrap_or_default() <= 0 {
        return Err(("keyId", "machine SSH key is required".into()));
    }
    for field in ["host", "user"] {
        if control(text(v, field)) {
            return Err((
                field,
                "SSH host and user must not contain NUL bytes or line breaks".into(),
            ));
        }
    }
    if !matches!(v["port"].as_i64(), Some(1..=65535)) {
        return Err(("port", "SSH port must be between 1 and 65535".into()));
    }
    if jump {
        Ok(())
    } else {
        sandbox(v)
    }
}

pub fn pool(v: &Value) -> Check {
    storage(v)?;
    if !valid_id(text(v, "id")) {
        return Err("pool id is invalid".into());
    }
    if text(v, "name").trim().is_empty() {
        return Err("pool name is required".into());
    }
    let members = list(v, "machines")?;
    if members.is_empty() {
        return Err("pool must contain at least one machine".into());
    }
    if !(1..=members.len() as u64).contains(&v["maxMachines"].as_u64().unwrap_or_default()) {
        return Err("max_machines must be between one and the number of pool machines".into());
    }
    if v["vmCpuMinutes"].as_i64().unwrap_or_default() < 0 {
        return Err("vm_cpu_minutes cannot be negative".into());
    }
    let sandbox = text(v, "sandbox");
    if !sandbox.is_empty() && !mode(sandbox) {
        return Err("pool sandbox must be auto, microvm, bwrap or none".into());
    }
    let root = text(v, "workspaceRoot");
    workspace_root(root).map_err(|why| format!("pool workspace_root: {why}"))?;
    if v["sharedHome"] != true && !root.starts_with('/') {
        return Err("a pool without shared_home requires an absolute workspace_root on shared persistent storage".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn account_identity_and_limits() {
        let mut user = json!({"username":"  Àlice","monthlyTokenLimit":0,"monthlyCostLimit":0});
        for value in ["  Àlice", "-name", "a/b", "a b", "a\0b", &"x".repeat(65)] {
            assert_eq!(username(value), Err(USERNAME_ERROR));
        }
        assert_eq!(username("  KİM.2_3- ").unwrap(), "kim.2_3-");
        user["username"] = "  ALICE ".into();
        assert_eq!(account(&mut user, false, "", 9), Err(PASSWORD_ERROR));
        account(&mut user, false, "", 10).unwrap();
        assert_eq!(user["name"], "alice");
        assert_eq!(user["role"], "user");
        assert!(account(&mut user, true, "", 0).is_err());
        assert!(account(&mut user, true, "bad\x7f", 0).is_err());
        account(&mut user, true, "oidc1", 0).unwrap();
        user["id"] = "saved".into();
        assert!(account(&mut user, true, "oidc2", 0).is_err());
        assert!(account(&mut user, true, "", 10).is_err());
        account(&mut user, true, "", 0).unwrap();
        assert!(account(&mut user, false, "oidc1", 0).is_err());
        account(&mut user, false, "", 0).unwrap();
        for (field, invalid) in [
            ("name", json!("é".repeat(129))),
            ("name", json!("a\nb")),
            ("role", json!("root")),
            ("monthlyTokenLimit", json!(1.5)),
            ("monthlyCostLimit", json!(-1)),
        ] {
            let mut profile = user.clone();
            profile[field] = invalid;
            assert!(account(&mut profile, false, "", 0).is_err(), "{field}");
        }
    }

    #[test]
    fn roots_stay_under_the_selected_directory() {
        for root in ["/", ".", "~/", "~/a/..", "~/../a", "/a/..", "~/a\nb"] {
            assert!(workspace_root(root).is_err(), "{root}");
        }
        for (root, ok) in [
            ("/srv/etc", true),
            ("~/etc", true),
            ("/srv/../etc/data", false),
            ("//sys/.", false),
        ] {
            assert_eq!(
                storage(&json!({"storage":[{"id":"d","path":root}]})).is_ok(),
                ok
            );
        }
    }

    #[test]
    fn machine_errors_identify_the_control_independently_of_the_message() {
        for (field, value) in [
            ("port", json!(0)),
            ("host", json!("h\n")),
            ("workspaceRoot", json!("/")),
            ("microVMCommand", json!("run")),
            ("gpuDevices", json!(["bad"])),
        ] {
            let mut m =
                json!({"name":"A","id":"a","host":"a","port":22,"user":"u","sandbox":"auto"});
            m[field] = value;
            assert_eq!(machine(&m, false).unwrap_err().0, field);
        }
    }

    #[test]
    fn machine_and_pool_key_rules_are_distinct() {
        let mut m = json!({"name":"A","id":"a","host":"a","port":22,"user":"u","sandbox":"auto"});
        assert!(machine(&m, false).is_ok());
        assert!(machine(&m, true).is_err());
        m["keyId"] = json!(2);
        m["gpuDevices"] = json!(["0000:01:1f.7"]);
        assert!(machine(&m, true).is_ok());
        for bad in [
            json!(["0000:01:20.0"]),
            json!(["0000:01:01.8"]),
            json!(["0000:01:00.0", "0000:01:00.0"]),
        ] {
            m["gpuDevices"] = bad;
            assert!(machine(&m, true).is_err());
        }
    }
}
