use super::*;
use gpui_kit::{
    Anchor,
    component::menu::{DropdownMenu as _, PopupMenuItem},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Machines,
    Pools,
}
impl Preferences {
    pub(super) fn work(&self, route: SettingsRoute, cx: &mut Context<Workspace>) -> gpui_kit::Div {
        let personal = !route.global;
        let mut content = page().child(self.block("machines", cx, |data, _| {
            let mut list = stack().gap_8();
            let can_pool = rows(data, "machines")
                .iter()
                .any(|m| m["jumpHostOnly"] != true);
            for (kind, key, label, action) in [
                (
                    Section::Machines,
                    "machines",
                    tr("Maschinen"),
                    tr("Maschine hinzufügen"),
                ),
                (Section::Pools, "pools", tr("Pools"), tr("Pool hinzufügen")),
            ] {
                let config = data.clone();
                let mut header = section(label);
                if kind == Section::Machines || can_pool {
                    header = header.child(
                        outlined(key, action, move || match kind {
                            Section::Machines => machines::editor::add_machine(personal),
                            Section::Pools => machines::editor::add_pool(&config, personal),
                        })
                        .icon(Glyph::Plus),
                    );
                }
                let mut body = panel();
                if rows(data, key).is_empty() {
                    body = body.child(note(match kind {
                        Section::Machines => tr("Füge einen SSH-Server als Arbeitsumgebung hinzu."),
                        Section::Pools if !can_pool => {
                            tr("Für einen Pool brauchst du mindestens eine Maschine.")
                        }
                        Section::Pools => tr("Fasse mehrere Maschinen zu einem Pool zusammen."),
                    }));
                }
                for (i, entry) in rows(data, key).iter().enumerate() {
                    body = body
                        .when(i > 0, |d| d.child(divider()))
                        .child(machine_row(kind, data, personal, entry));
                }
                let config = data.clone();
                let advanced = if kind == Section::Machines {
                    tr("SSH-Schlüssel & YAML")
                } else {
                    tr("Pool per YAML anlegen")
                };
                body = body.child(divider()).child(
                    div().flex().py_1().child(
                        launch(format!("yaml-{key}"), advanced, move || match kind {
                            Section::Machines => machines::editor::machines(personal),
                            Section::Pools => machines::editor::pool(&config, personal, ""),
                        })
                        .icon(if kind == Section::Machines {
                            Glyph::Key
                        } else {
                            Glyph::FileCode
                        })
                        .text_color(color(MUTED)),
                    ),
                );
                list = list.child(group(header, body));
            }
            list
        }));
        if personal {
            content = content.child(group(
                section(tr("Speicherplatz der Chats")),
                panel().child(self.block("agentWorkspaces", cx, |data, _| {
                    let entries = rows(data, "agentWorkspaces");
                    if entries.is_empty() {
                        return note(tr("Keine Arbeitsverzeichnisse vorhanden."));
                    }
                    let mut files = stack();
                    for (i, item) in entries.iter().take(5).enumerate() {
                        let target = item.clone();
                        files = files.when(i > 0, |d| d.child(divider())).child(
                            row(text(item, "name"), storage::machine_name(item)).child(launch(
                                format!("files-{i}"),
                                tr("Dateien verwalten"),
                                move || storage::details(target.clone()),
                            )),
                        );
                    }
                    files.child(divider()).child(div().flex().py_1().child(link(
                        route,
                        Detail::Storage,
                        tr("Alle anzeigen"),
                    )))
                })),
            ));
        } else {
            content = content.child(group(
                section(tr("MicroVMs")),
                panel().child(self.block("vmPythonSettings", cx, |data, _| {
                    let names = rows(&data["vmPythonSettings"], "packages")
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", ");
                    row(tr("Python-Pakete für MicroVMs"), names).child(link(
                        route,
                        Detail::Python,
                        tr("Bearbeiten"),
                    ))
                })),
            ));
        }
        content
    }
}

fn machine_row(section: Section, data: &Rc<Value>, personal: bool, item: &Value) -> gpui_kit::Div {
    let pool = section == Section::Pools;
    let id = text(item, "id");
    let mut details = if pool {
        rows(item, "memberIds")
            .iter()
            .filter_map(|member| {
                rows(data, "machines")
                    .iter()
                    .find(|machine| machine["id"] == *member)
                    .map(|machine| text(machine, "name").to_owned())
            })
            .collect::<Vec<_>>()
    } else {
        let port = item["port"].as_u64().unwrap_or(22);
        vec![format!(
            "{}@{}:{port}",
            text(item, "user"),
            text(item, "host")
        )]
    };
    if item["jumpHostOnly"] == true {
        details.push(tr("Jump-Host").into());
    }
    if rows(item, "properties").iter().any(|property| {
        property
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("gpu"))
    }) {
        details.push("GPU".into());
    }
    let target = id.to_owned();
    let test = launch(
        format!("test-{}-{id}", if pool { "pool" } else { "machine" }),
        tr("Verbindung testen"),
        move || {
            if pool {
                machines::probe_pool(&target)
            } else {
                machines::probe(&target)
            }
        },
    )
    .icon(Glyph::Activity);
    let mut actions = div().flex().items_center().gap_1().child(test);
    if pool {
        let data = data.clone();
        let edit = id.to_owned();
        let remove = item.clone();
        actions = actions.child(
            kit_button(format!("pool-actions-{id}"))
                .ghost()
                .size(px(36.))
                .icon(Glyph::Ellipsis)
                .accessibility_label(format!("{} · {}", tr("Aktionen"), text(item, "name")))
                .tooltip(tr("Aktionen"))
                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                    let (data, edit, remove) = (data.clone(), edit.clone(), remove.clone());
                    menu.item(
                        PopupMenuItem::new(tr("Pool-YAML bearbeiten"))
                            .icon(Glyph::Pencil)
                            .on_click(move |_, _, _| {
                                forms::detail(|| machines::editor::pool(&data, personal, &edit))
                            }),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new(tr("Löschen"))
                            .icon(Glyph::Trash)
                            .on_click(move |_, _, _| {
                                forms::detail(|| machines::remove_pool(&remove))
                            }),
                    )
                }),
        );
    }
    decorated_row(
        Some(if pool { Glyph::Layers } else { Glyph::Server }),
        text(item, "name"),
        details.join(", "),
    )
    .child(actions)
}
