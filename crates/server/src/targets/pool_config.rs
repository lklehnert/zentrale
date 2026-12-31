use super::*;
use serde_json::Map;

pub(super) const MAX_YAML: usize = 96 * 1024;
const POOL_FIELDS: &[(&str, &str)] = &[
    ("id", "id"),
    ("name", "name"),
    ("member_ids", "memberIds"),
    ("machines", "machines"),
    ("known_hosts", "knownHosts"),
    ("sandbox", "sandbox"),
    ("workspace_root", "workspaceRoot"),
    ("max_machines", "maxMachines"),
    ("vm_cpu_minutes", "vmCpuMinutes"),
    ("shared_home", "sharedHome"),
    ("single_user", "singleUser"),
    ("storage", "storage"),
    ("quota_command", "quotaCommand"),
];
pub(super) const MACHINE_FIELDS: &[(&str, &str)] = &[
    ("id", "id"),
    ("name", "name"),
    ("host", "host"),
    ("port", "port"),
    ("user", "user"),
    ("jumps", "jumps"),
    ("properties", "properties"),
    ("sandbox", "sandbox"),
    ("gpu_devices", "gpuDevices"),
    ("jump_host_only", "jumpHostOnly"),
    ("workspace_root", "workspaceRoot"),
    ("storage", "storage"),
    ("quota_command", "quotaCommand"),
    ("single_user", "singleUser"),
    ("containers", "containers"),
    ("microvm_command", "microVMCommand"),
    ("known_hosts", "knownHosts"),
];
const INVALID: &str = "Ungültige Pool-Konfiguration.";
const KEY: &str = "Ungültiger SSH-Schlüssel.";

pub fn configuration(db: &Connection, user: &Value, id: &str) -> Result<Value> {
    let data = owned(db, "pool", id, user)?;
    Ok(json!({"yaml":source(&data)?, "keyId":data["keyId"]}))
}

pub(super) fn fields(data: &Value, mapping: &[(&str, &str)], to_yaml: bool) -> Result<Value> {
    let fields = data.as_object().ok_or(INVALID)?;
    if !to_yaml
        && let Some(key) = fields
            .keys()
            .find(|key| !mapping.iter().any(|(yaml, _)| yaml == key))
    {
        return Err(Error::InvalidDetail(format!(
            "Unbekanntes YAML-Feld {key}."
        )));
    }
    let fields = mapping
        .iter()
        .filter_map(|&(yaml, json)| {
            let (from, to) = if to_yaml { (json, yaml) } else { (yaml, json) };
            fields
                .get(from)
                .filter(|value| !value.is_null())
                .map(|value| (to.to_owned(), value.clone()))
        })
        .collect::<Map<_, _>>();
    if !to_yaml {
        for key in ["singleUser", "jumpHostOnly", "sharedHome"] {
            if fields.get(key).is_some_and(|v| !v.is_boolean()) {
                return Err("Für Schalter sind nur true und false zulässig.".into());
            }
        }
        if let Some(name) = fields.get("name")
            && name.as_str().and_then(config::display_name).is_none()
        {
            return Err("Ungültiger Name".into());
        }
    }
    Ok(fields.into())
}

pub(super) fn source(pool: &Value) -> Result<String> {
    let saved = text(pool, "configurationYaml");
    if !saved.is_empty() {
        return Ok(saved.to_owned());
    }
    let mut yaml = fields(pool, POOL_FIELDS, true)?;
    if let Some(peers) = yaml.get_mut("machines").and_then(Value::as_array_mut) {
        for peer in peers {
            *peer = fields(peer, MACHINE_FIELDS, true)?;
        }
    }
    serde_yaml_ng::to_string(&yaml).map_err(|_| INVALID.into())
}

pub(super) fn document(value: &Value) -> Result<(&str, Value)> {
    let yaml = value
        .as_str()
        .filter(|s| s.len() <= MAX_YAML)
        .ok_or(INVALID)?;
    let value = serde_yaml_ng::from_str(yaml)
        .map_err(|error| Error::InvalidDetail(format!("Ungültiges YAML. {error}")))?;
    Ok((yaml, value))
}

pub(super) fn update(db: &Connection, input: &Value, pool: &mut Value, exists: bool) -> Result<()> {
    if let Some(selected) = input.get("keyId")
        && *selected != pool["keyId"]
    {
        if pool["sshKeys"].is_object() {
            return Err("Dieser Pool verwendet automatisch verwaltete SSH-Schlüssel.".into());
        }
        if !selected.is_null()
            && !identity::keyring(db, text(pool, "ownerId"))?["sshKeys"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|k| k["id"] == *selected)
        {
            return Err(KEY.into());
        }
        pool["keyId"] = selected.clone();
    }
    if let Some(yaml) = input.get("yaml") {
        let (yaml, document) = document(yaml)?;
        if !exists || yaml != source(pool)? {
            let mut config = fields(&document, POOL_FIELDS, false)?;
            if !config["id"].is_null() && config["id"] != pool["id"] {
                return Err("Die ID des Pools kann nicht geändert werden.".into());
            }
            if config.get("machines").is_some() && config.get("memberIds").is_some() {
                return Err("Verwende entweder member_ids oder machines.".into());
            }
            if let Some(peers) = config.get_mut("machines").and_then(Value::as_array_mut) {
                for peer in peers {
                    *peer = fields(peer, MACHINE_FIELDS, false)?;
                }
            }
            apply(db, pool, &config, exists)?;
            pool["configurationYaml"] = yaml.into();
        }
    } else {
        // Keep the structured API usable by older clients.
        apply(
            db,
            pool,
            &json!({"name":input["name"],"memberIds":input["memberIds"]}),
            exists,
        )?;
        pool.as_object_mut().unwrap().remove("configurationYaml");
    }
    if pool["machines"].is_array() && pool["keyId"].is_null() && !pool["sshKeys"].is_object() {
        return Err("Wähle einen SSH-Schlüssel für den Pool aus.".into());
    }
    Ok(())
}

fn apply(db: &Connection, pool: &mut Value, config: &Value, exists: bool) -> Result<()> {
    let name = config::display_name(text(config, "name")).ok_or("Ungültiger Name")?;
    let owner = text(pool, "ownerId").to_owned();
    let invalid_members = "Bitte gültige Maschinen für den Pool angeben.";
    workspace::known_hosts(&config["knownHosts"])?;
    if let Some(ids) = config["memberIds"].as_array() {
        let seen: HashSet<_> = ids.iter().filter_map(Value::as_str).collect();
        if seen.len() != ids.len()
            || ids.len() > 128
            || ids.is_empty() && !exists
            || named_machines(db, &config["memberIds"], &owner)?.len() != ids.len()
        {
            return Err(invalid_members.into());
        }
        pool.as_object_mut().unwrap().remove("machines");
        if let Some(previous) = pool["legacyMemberIds"].as_array_mut() {
            previous.retain(|id| ids.contains(id));
        }
        pool["memberIds"] = config["memberIds"].clone();
    } else {
        let mut peers = config["machines"]
            .as_array()
            .filter(|peers| !peers.is_empty() && peers.len() <= 128)
            .ok_or(invalid_members)?
            .clone();
        let mut seen = HashSet::new();
        for peer in &mut peers {
            if peer["name"].is_null() {
                peer["name"] = peer["id"].clone();
            }
            if pool["sshKeys"].is_object() && peer["knownHosts"].is_null() {
                peer["knownHosts"] = "".into();
            }
            peer["port"] = if peer["port"].is_null() {
                22.into()
            } else {
                peer["port"].clone()
            };
            if peer["sandbox"].is_null() {
                peer["sandbox"] = if config["sandbox"].is_null() {
                    "auto".into()
                } else {
                    config["sandbox"].clone()
                };
            }
            peer["ownerId"] = owner.as_str().into();
            peer["keyId"] = pool["keyId"].clone();
            peer["sshKeys"] = pool["sshKeys"].clone();
            workspace::known_hosts(&peer["knownHosts"])?;
            config::machine(peer, !pool["sshKeys"].is_object()).map_err(|(field, error)| {
                Error::InvalidDetail(format!("{} · {field}: {error}", text(peer, "id")))
            })?;
            workspace::validate_machine(db, peer)?;
            if peer["jumpHostOnly"] == true || !seen.insert(text(peer, "id").to_owned()) {
                return Err(invalid_members.into());
            }
            peer.as_object_mut().unwrap().remove("ownerId");
            peer.as_object_mut().unwrap().remove("keyId");
            peer.as_object_mut().unwrap().remove("sshKeys");
        }
        pool.as_object_mut().unwrap().remove("memberIds");
        pool.as_object_mut().unwrap().remove("legacyMemberIds");
        pool["machines"] = peers.into();
    }
    for &(_, field) in POOL_FIELDS.iter().skip(4) {
        let data = pool.as_object_mut().unwrap();
        if let Some(value) = config.get(field) {
            data.insert(field.into(), value.clone());
        } else {
            data.remove(field);
        }
    }
    pool["name"] = name.into();
    Ok(())
}
