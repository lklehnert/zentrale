use super::*;
use crate::forms::{append, element};
use web_sys::{Element, HtmlInputElement};
use zentrale_engine::config;

const SAVE: &str = "saveMachine";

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
    let title = if new {
        tr("Neue Fernmaschine")
    } else {
        tr("Maschine bearbeiten")
    };
    let mut form = Form::new(title, tr("Speichern"), SAVE, json!({"input":v}));
    if new {
        form = form.page(tr("Wie erreichen wir die Maschine?"))
    }
    form = form
        .field("input.name", "Name", "text", text(&v, "name"))
        .field("input.host", "Host", "text", text(&v, "host"))
        .field("input.port", "SSH-Port", "number", &v["port"].to_string())
        .field("input.user", tr("Benutzer"), "text", text(&v, "user"));
    let port: HtmlInputElement = form.control("input.port");
    port.set_min("1");
    port.set_max("65535");
    port.set_step("1");
    if new {
        form = form.page(tr("Wie meldet sich die Zentrale an?"))
    }
    keys::selector(&mut form, data, &v, "machine", Some(!owner.is_empty()));
    let page = form.controls.clone();
    let route = append(&page, "details", "");
    append(&route, "summary", tr("SSH-Route"));
    if v["jumpHostOnly"] == true || !rows(&v, "jumps").is_empty() {
        route.set_attribute("open", "").unwrap();
    }
    form.controls = route;
    form = jumps(form, data, &v);
    form = form.check(
        "input.jumpHostOnly",
        tr("Nur als Jump-Host verwenden"),
        v["jumpHostOnly"] == true,
    );
    let gpu = |v: &Value| {
        v.as_str()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("gpu"))
    };
    let properties = rows(&v, "properties");
    let other = Value::Array(properties.iter().filter(|v| !gpu(v)).cloned().collect());
    form.controls = page.clone();
    form = form.check(
        "detectGpu",
        tr("GPU in der MicroVM verwenden"),
        properties.iter().any(gpu),
    );
    let advanced = append(&page, "details", "");
    advanced.set_class_name("machine-vm");
    append(&advanced, "summary", tr("VM-Einstellungen"));
    form.controls = advanced;
    form = form
        .note(tr("Automatisch und MicroVM starten Goose in einer eigenen VM. Für NVIDIA die PCI-Liste leer lassen."))
        .field(
            "input.workspaceRoot",
            tr("Arbeitsverzeichnis (optional)"),
            "blank",
            text(&v, "workspaceRoot"),
        )
        .select(
            "input.sandbox",
            "Sandbox",
            pick(&[
                (tr("Automatisch"), "auto"),
                ("MicroVM", "microvm"),
                ("bwrap + cgroups", "bwrap"),
                (tr("Ohne Sandbox"), "none"),
            ]),
            &v["sandbox"],
        )
        .check(
            "input.singleUser",
            tr("Nur als alleiniger Benutzer"),
            v["singleUser"] == true,
        )
        .check(
            "input.containers",
            tr("Container-Runtime freigeben"),
            v["containers"] == true,
        );
    form = form
        .list("input.gpuDevices", tr("GPU-PCI-Geräte"), &v["gpuDevices"])
        .list(
            "input.properties",
            tr("Eigenschaften (kommagetrennt)"),
            &other,
        )
        .field(
            "input.microVMCommand",
            tr("Eigener MicroVM-Runner (optional)"),
            "blank",
            text(&v, "microVMCommand"),
        )
        .prepare(prepare);
    form.controls = page;
    if new { form.guided() } else { form.save() }
}

fn prepare(args: &mut Value) -> Result<(), String> {
    let detect = args["detectGpu"].take() == true;
    let m = &mut args["input"];
    if detect && let Some(properties) = m["properties"].as_array_mut() {
        properties.push(json!("GPU"));
    }
    if let Some(devices) = m["gpuDevices"].as_array_mut() {
        for d in devices {
            if let Value::String(pci) = d {
                pci.make_ascii_lowercase()
            }
        }
    }
    config::machine(m, true).map_err(|(field, why)| {
        forms::focus(&format!("input.{field}"));
        why
    })
}

fn jumps(form: Form, data: &Value, machine: &Value) -> Form {
    let choices: Vec<_> = rows(data, "machines")
        .iter()
        .filter(|m| m["id"] != machine["id"] && rows(m, "jumps").is_empty())
        .map(|m| (text(m, "id").to_owned(), text(m, "name").to_owned()))
        .collect();
    if choices.is_empty() && rows(machine, "jumps").is_empty() {
        return form;
    }
    let form = form.list(
        "input.jumps",
        tr("Jump-Hosts (in Reihenfolge)"),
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
    let selected = Rc::new(selected);
    buttons.set_text_content(None);
    for id in selected.iter().chain(
        choices
            .iter()
            .map(|(id, _)| id)
            .filter(|id| !selected.contains(id)),
    ) {
        let name = choices.iter().find(|(k, _)| k == id).map_or(id, |(_, n)| n);
        let index = selected.iter().position(|k| k == id);
        let caption = match index {
            Some(i) => format!("{}. {name} ×", i + 1),
            None => format!("+ {name}"),
        };
        let (choices, selected, id) = (choices.clone(), selected.clone(), id.clone());
        Form::button(buttons, &caption, move || {
            let mut next = selected.as_ref().clone();
            if let Some(i) = index {
                next.remove(i);
            } else {
                next.push(id.clone());
            }
            element("route-ids")
                .unchecked_into::<HtmlInputElement>()
                .set_value(&next.join(","));
            render_route(&element("route-choices"), choices.clone());
        });
    }
}
