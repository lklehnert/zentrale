use super::*;
use crate::{
    browser::{label as tr, post},
    forms::{append, element},
};
use wasm_bindgen_futures::spawn_local;
use web_sys::{Element, HtmlButtonElement, HtmlInputElement, HtmlSelectElement};
use zentrale_engine::config;

const SAVE: &str = "mutation($input:MachineInput!){saveMachine(input:$input){id}}";

pub(super) fn machine(data: &Value, owner: &str, mut v: Value) {
    let new = v["id"].is_null();
    if new {
        let id = match receipt_id() {
            Ok(id) => id,
            Err(why) => return inspect("SSH", &why),
        };
        v = json!({"id":id,"port":22,"sandbox":"auto"});
    }
    v["ownerId"] = json!(owner);
    if text(&v, "workspaceRoot").is_empty() {
        v["workspaceRoot"] = json!("~/.local/share/zentrale/projects")
    }
    let title = if new {
        tr("Neue Fernmaschine", "New remote machine")
    } else {
        tr("Maschine bearbeiten", "Edit machine")
    };
    let mut form = Form::new(title, tr("Speichern", "Save"), SAVE, json!({"input":v}));
    if new {
        form = form.page(tr(
            "Wie erreichen wir die Maschine?",
            "How do we reach the machine?",
        ))
    }
    form = form
        .field("input.name", "Name", "text", text(&v, "name"))
        .field("input.host", "Host", "text", text(&v, "host"))
        .field("input.port", "SSH-Port", "number", &v["port"].to_string())
        .field(
            "input.user",
            tr("Benutzer", "User"),
            "text",
            text(&v, "user"),
        );
    let port: HtmlInputElement = form.control("input.port");
    port.set_min("1");
    port.set_max("65535");
    port.set_step("1");
    if new {
        form = form.page(tr(
            "Wie meldet sich die Zentrale an?",
            "How should Zentrale sign in?",
        ))
    }
    authentication(&mut form, data, &v, !owner.is_empty());
    form = jumps(form, data, &v);
    if new {
        form = form.page(tr(
            "Wie sollen Agenten hier arbeiten?",
            "How should agents work here?",
        ))
    }
    form = form.check(
        "input.jumpHostOnly",
        tr("Nur als Jump-Host verwenden", "Use as jump host only"),
        v["jumpHostOnly"] == true,
    );
    let jump: HtmlInputElement = form.control("input.jumpHostOnly");
    let environment = append(&form.controls, "div", "");
    let page = form.controls.clone();
    form.controls = environment.clone();
    form = form
        .field(
            "input.workspaceRoot",
            tr(
                "Persistentes Projektverzeichnis",
                "Persistent project directory",
            ),
            "text",
            text(&v, "workspaceRoot"),
        )
        .select(
            "input.sandbox",
            "Sandbox",
            pick(&[
                (tr("Automatisch", "Automatic"), "auto"),
                ("MicroVM", "microvm"),
                ("bwrap + cgroups", "bwrap"),
                (tr("Nur Auto-Approval", "Auto-approval only"), "none"),
            ]),
            &v["sandbox"],
        )
        .note(tr(
            "Automatisch erfordert eine VM. Fehlen die Voraussetzungen, stoppt die Ausführung.",
            "Automatic requires a VM. Execution stops if prerequisites are missing.",
        ))
        .check(
            "input.singleUser",
            tr("Nur als alleiniger Benutzer", "Single-user only"),
            v["singleUser"] == true,
        )
        .check(
            "input.containers",
            tr("Container-Runtime freigeben", "Allow container runtime"),
            v["containers"] == true,
        );
    let root: HtmlInputElement = form.control("input.workspaceRoot");
    let toggle = move || {
        let only = element("jump-only")
            .unchecked_into::<HtmlInputElement>()
            .checked();
        root.set_required(!only);
        environment
            .toggle_attribute_with_force("hidden", only)
            .unwrap();
    };
    jump.set_id("jump-only");
    toggle();
    jump.set_onchange(Some(
        Closure::<dyn Fn()>::new(toggle)
            .into_js_value()
            .unchecked_ref(),
    ));
    if new {
        let advanced = append(&form.controls, "details", "");
        let summary = append(
            &advanced,
            "summary",
            tr("Erweiterte Einstellungen", "Advanced settings"),
        );
        summary.set_attribute("role", "button").unwrap();
        form.controls = advanced;
    }
    form=form.list("input.gpuDevices",tr("GPU-PCI-Geräte","GPU PCI devices"),&v["gpuDevices"])
        .note(tr("Die Eigenschaft GPU aktiviert die automatische Erkennung. Explizite PCI-Adressen erfordern VFIO und Gasttreiber.","The GPU property enables automatic detection. Explicit PCI addresses require VFIO and guest drivers."))
        .list("input.properties",tr("Eigenschaften (kommagetrennt)","Properties (comma separated)"),&v["properties"])
        .field("input.microVMCommand",tr("Eigener MicroVM-Runner (optional)","Custom MicroVM runner (optional)"),"blank",text(&v,"microVMCommand"))
        .note(tr("Leer lassen für den integrierten QEMU/KVM-Runner.","Leave blank to use the built-in QEMU/KVM runner."))
        .prepare(prepare);
    form.controls = page;
    if new { form.guided() } else { form.save() }
}

fn prepare(args: &mut Value) -> Result<(), String> {
    let m = &mut args["input"];
    if let Some(devices) = m["gpuDevices"].as_array_mut() {
        for d in devices {
            if let Value::String(pci) = d {
                pci.make_ascii_lowercase()
            }
        }
    }
    if let Err(why) = config::machine(m, true) {
        let controls = element("controls");
        if let Some(details) = controls.query_selector("details").unwrap() {
            details.set_attribute("open", "").unwrap()
        }
        let name = if why.contains("microvm_command") {
            "microVMCommand"
        } else if why.contains("directory") || why.contains("workspace") {
            "workspaceRoot"
        } else {
            "gpuDevices"
        };
        if let Some(input) = controls
            .query_selector(&format!("[name='input.{name}']"))
            .unwrap()
        {
            let _ = input.unchecked_into::<HtmlInputElement>().focus();
        }
        return Err(why);
    }
    Ok(())
}

fn add_key(select: &HtmlSelectElement, k: &Value, selected: bool) {
    let id = k["id"].to_string();
    let mut caption = text(k, "name").to_owned();
    if caption.is_empty() {
        caption = format!("{} {id}", tr("Schlüssel", "Key"))
    }
    let option = append(select, "option", &caption);
    option.set_attribute("value", &id).unwrap();
    option
        .set_attribute("data-public", text(k, "publicKey"))
        .unwrap();
    if selected {
        select.set_value(&id)
    }
}

fn copy_selected() {
    let row = element("key-copy");
    row.set_text_content(None);
    if let Some(option) = element("machine-key")
        .query_selector("option:checked")
        .unwrap()
        && let Some(key) = option
            .get_attribute("data-public")
            .filter(|s| !s.is_empty())
    {
        forms::copy(
            &row,
            tr("Öffentlichen Schlüssel kopieren", "Copy public key"),
            &key,
        )
    }
}

fn authentication(form: &mut Form, data: &Value, v: &Value, personal: bool) {
    let select = form.id_selector("input.keyId", tr("SSH-Schlüssel", "SSH key"));
    select.set_id("machine-key");
    append(&select, "option", tr("Bitte wählen", "Choose a key"))
        .set_attribute("value", "")
        .unwrap();
    for key in rows(data, "sshKeys") {
        let current = key["id"] == v["keyId"];
        if current
            || key["canDelete"] == true
            || (key["purpose"] == "machine" && key["purposeId"] == v["id"])
        {
            add_key(&select, key, current)
        }
    }
    append(
        &form.controls,
        "p",
        tr(
            "Hinterlege den öffentlichen Schlüssel auf der Maschine in ~/.ssh/authorized_keys.",
            "Add the public key to ~/.ssh/authorized_keys on the machine.",
        ),
    );
    let actions = append(&form.controls, "div", "");
    actions.set_class_name("actions");
    append(&actions, "span", "").set_id("key-copy");
    select.set_onchange(Some(
        Closure::<dyn Fn()>::new(copy_selected)
            .into_js_value()
            .unchecked_ref(),
    ));
    copy_selected();
    Form::button(
        &actions,
        tr("Neuen SSH-Schlüssel erzeugen", "Generate a new SSH key"),
        move || {
            let scope = forms::generation();
            let generate = element("generate-key").unchecked_into::<HtmlButtonElement>();
            let apply = element("apply").unchecked_into::<HtmlButtonElement>();
            generate.set_disabled(true);
            apply.set_disabled(true);
            forms::clear_feedback();
            spawn_local(async move {
                let reply = post(
                    keys::GENERATE,
                    json!({"personal":personal,"compatibility":false}),
                )
                .await;
                if scope != forms::generation() {
                    return;
                }
                generate.set_disabled(false);
                apply.set_disabled(false);
                match reply {
                    Ok(data) if data["generateSSHKey"]["id"].is_number() => {
                        add_key(
                            &element("machine-key").unchecked_into(),
                            &data["generateSSHKey"],
                            true,
                        );
                        copy_selected();
                    }
                    Ok(_) => element("problem")
                        .set_text_content(Some(tr("Schlüssel fehlt.", "Missing key."))),
                    Err(err) => element("problem").set_text_content(Some(&err)),
                }
            });
        },
    )
    .set_id("generate-key");
}

fn jumps(form: Form, data: &Value, machine: &Value) -> Form {
    let choices: Vec<_> = rows(data, "machines")
        .iter()
        .filter(|m| m["id"] != machine["id"])
        .map(|m| (text(m, "id").to_owned(), text(m, "name").to_owned()))
        .collect();
    if choices.is_empty() && rows(machine, "jumps").is_empty() {
        return form;
    }
    let form = form.list(
        "input.jumps",
        tr("Jump-Hosts (in Reihenfolge)", "Jump hosts (in order)"),
        &machine["jumps"],
    );
    let ids: HtmlInputElement = form.control("input.jumps");
    ids.set_id("route-ids");
    ids.set_type("hidden");
    let buttons = append(&form.controls, "div", "");
    buttons.set_class_name("actions");
    buttons.set_id("route-choices");
    render_route(&buttons, Rc::new(choices));
    form
}

fn render_route(buttons: &Element, choices: Rc<Vec<(String, String)>>) {
    let ids = element("route-ids").unchecked_into::<HtmlInputElement>();
    let selected: Vec<_> = ids
        .value()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    buttons.set_text_content(None);
    for id in selected.iter().chain(
        choices
            .iter()
            .map(|(id, _)| id)
            .filter(|id| !selected.contains(id)),
    ) {
        let name = choices.iter().find(|(k, _)| k == id).map_or(id, |(_, n)| n);
        let mut next = selected.clone();
        let caption = if let Some(index) = next.iter().position(|k| k == id) {
            next.remove(index);
            format!("{}. {name} ×", index + 1)
        } else {
            next.push(id.clone());
            format!("+ {name}")
        };
        let choices = choices.clone();
        Form::button(buttons, &caption, move || {
            element("route-ids")
                .unchecked_into::<HtmlInputElement>()
                .set_value(&next.join(","));
            render_route(&element("route-choices"), choices.clone());
        });
    }
}
