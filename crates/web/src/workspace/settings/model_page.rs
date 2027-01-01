use super::*;
use gpui_kit::{
    Anchor,
    component::menu::{DropdownMenu as _, PopupMenuItem},
};
use models::releases::title;
use zentrale_engine::models::same;

fn provider<'a>(data: &'a Value, model: &'a Value) -> &'a str {
    rows(data, "modelProviders")
        .iter()
        .find(|p| p["id"] == model["providerId"])
        .map_or_else(|| text(model, "providerId"), |p| text(p, "name"))
}

fn inherited<'a>(policy: &'a Value, role: &str) -> Option<&'a Value> {
    let list = rows(policy, "presets");
    list.iter()
        .find(|m| same(m, &policy["defaults"][role]))
        .or_else(|| if role == "main" { list.first() } else { None })
}

fn choose(data: &Value, global: bool, role: &str) {
    let policy = &data["modelPresetPolicy"];
    let mut args = if global {
        json!({"revision":policy["revision"],"presets":policy["presets"],"defaults":policy["defaults"]})
    } else {
        json!({"defaults":data["personalModelDefaults"]})
    };
    let current = &args["defaults"][role];
    let fallback = if !global {
        let label = tr("Vorgabe übernehmen");
        let value = inherited(policy, role).map(title).unwrap_or_else(|| {
            if role == "main" {
                tr("Nicht festgelegt")
            } else {
                tr("Chatmodell")
            }
        });
        (label, value)
    } else if role == "main" {
        (tr("Erstes freigegebenes Modell"), "")
    } else {
        (tr("Gesprächsmodell mit wenig Denkaufwand"), "")
    };
    let mut options = vec![(fallback.0.to_owned(), fallback.1.to_owned(), json!({}))];
    for model in rows(policy, "presets") {
        let choice = if same(current, model) { current } else { model };
        options.push((
            title(model).to_owned(),
            provider(data, model).to_owned(),
            choice.clone(),
        ));
    }
    let heading = if role == "main" {
        tr("Modell für neue Chats")
    } else {
        tr("Automatische Prüfung")
    };
    let message = if global {
        tr("Gilt für alle Konten ohne eigene Auswahl.")
    } else {
        tr("Mit der Vorgabe übernimmst du auch künftige Änderungen der Administration.")
    };
    let field = if role == "main" {
        "defaults.main"
    } else {
        "defaults.approver"
    };
    let query = if global {
        "setModelPresetPolicy"
    } else {
        "setPersonalModelDefaults"
    };
    let current = current.clone();
    if args["defaults"].is_null() {
        args["defaults"] = json!({});
    }
    let form = Form::new(heading, tr("Übernehmen"), query, args).note(message);
    if options.len() <= 8 {
        form.radio_choices(field, tr("Modell"), options, &current)
            .save();
    } else {
        let items = options.into_iter().map(|(title, detail, value)| {
            let label = if detail.is_empty() {
                title
            } else {
                format!("{title} · {detail}")
            };
            (label, value)
        });
        form.select(field, tr("Modell"), items, &current)
            .searchable(field, tr("Modell suchen"))
            .save();
    }
}

fn defaults(data: &Rc<Value>, global: bool, narrow: bool) -> gpui_kit::Div {
    let policy = &data["modelPresetPolicy"];
    let list = rows(policy, "presets");
    let header = section(if global {
        tr("Vorgabe für neue Chats")
    } else {
        tr("Standardmodell")
    });
    let mut content = panel();
    if list.is_empty() {
        return group(
            header,
            content.child(note(tr("Noch keine Modelle freigegeben."))),
        );
    }
    for role in ["main", "approver"] {
        let personal = (!global)
            .then(|| {
                list.iter()
                    .find(|m| same(m, &data["personalModelDefaults"][role]))
            })
            .flatten();
        let choice = personal.or_else(|| inherited(policy, role));
        let snapshot = data.clone();
        let open = move || choose(&snapshot, global, role);
        if role == "main" {
            let model = choice.unwrap();
            let source = if global {
                tr("Für Konten ohne eigene Auswahl")
            } else if personal.is_some() {
                tr("Eigene Auswahl")
            } else if same(model, &policy["defaults"]["main"]) {
                tr("Vorgabe der Administration")
            } else {
                tr("Erstes verfügbares Modell")
            };
            let detail = format!("{} · {source}", provider(data, model));
            let label = if global {
                tr("Vorgabe ändern")
            } else {
                tr("Modell wählen")
            };
            content = content.child(
                decorated_row(Some(Glyph::Layers), title(model), detail).child(
                    outlined("model-main", label, open)
                        .primary()
                        .h(px(38.))
                        .when(narrow, |b| b.w_full()),
                ),
            );
        } else {
            let label = tr("Automatische Prüfung");
            let value = choice.map(title).unwrap_or_else(|| tr("Chatmodell"));
            content = content.child(divider()).child(
                row(label, "").child(
                    kit_button("model-review")
                        .ghost()
                        .h(px(36.))
                        .max_w_full()
                        .gap_2()
                        .accessibility_label(format!("{label} · {value}"))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .text_color(color(ACCENT))
                                .child(value.to_owned()),
                        )
                        .child(icon(Glyph::ChevronRight, 15., ACCENT))
                        .on_click(move |_, _, _| forms::detail(&open)),
                ),
            );
        }
    }
    group(header, content)
}

fn releases(data: &Value, route: SettingsRoute) -> gpui_kit::Div {
    let policy = &data["modelPresetPolicy"];
    let list = rows(policy, "presets");
    let header = section(tr("Modellfreigaben")).child(link(
        route,
        Detail::Releases,
        tr("Freigaben verwalten"),
    ));
    if list.is_empty() {
        return header;
    }
    let mut content = panel();
    for (i, model) in list.iter().take(4).enumerate() {
        let primary = inherited(policy, "main").is_some_and(|default| same(default, model));
        let status = if primary {
            tr("Standardmodell")
        } else {
            tr("Freigegeben")
        };
        content = content.when(i > 0, |d| d.child(divider())).child(
            row(title(model), provider(data, model)).child(
                div()
                    .text_sm()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(color(if primary { TINT } else { CODE }))
                    .text_color(color(if primary { ACCENT } else { MUTED }))
                    .child(status),
            ),
        );
    }
    if list.len() > 4 {
        content = content.child(divider()).child(
            div()
                .py_3()
                .text_sm()
                .text_color(color(MUTED))
                .child(format!("+ {} {}", list.len() - 4, tr("weitere Modelle"))),
        );
    }
    group(header, content)
}

fn connections(data: &Value, route: SettingsRoute) -> gpui_kit::Div {
    let global = route.global;
    let config = if global {
        &data["modelServer"]
    } else {
        &data["connections"]
    };
    let locked = config["locked"] == true;
    let own = rows(config, "additional");
    let mut header = section(if global {
        tr("Verbundene Anbieter")
    } else {
        tr("Anbieter")
    });
    if !locked {
        let new = if global && text(config, "url").is_empty() {
            config.clone()
        } else {
            json!({"create":true,"personal":!global})
        };
        let add = kit_button("provider-add")
            .outline()
            .h(px(36.))
            .icon(Glyph::Plus)
            .label(tr("Verbinden"))
            .accessibility_label(tr("Anbieter verbinden"));
        header = if own.iter().any(|item| item["chatgpt"] == true) {
            header.child(add.on_click(move |_, _, _| forms::detail(|| providers::connect(&new))))
        } else {
            header.child(
                add.dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                    let config = new.clone();
                    menu.item(
                        PopupMenuItem::new(tr("Anbieter mit API-Schlüssel"))
                            .icon(Glyph::Key)
                            .on_click(move |_, _, _| forms::detail(|| providers::connect(&config))),
                    )
                    .item(
                        PopupMenuItem::new(tr("ChatGPT verbinden"))
                            .icon(Glyph::Link)
                            .on_click(move |_, _, _| {
                                forms::detail(|| providers::pair_chatgpt(!global))
                            }),
                    )
                }),
            )
        };
    }
    let mut content = panel();
    // A server-managed provider deliberately omits its URL.
    let primary = global && (locked || !text(config, "url").is_empty());
    let shared = rows(data, "personalProviders");
    if !primary && own.is_empty() && shared.is_empty() {
        content = content.child(note(tr("Noch keine Anbieter verbunden.")));
    }
    for (i, item) in shared.iter().enumerate() {
        let saved = item["hasKey"] == true;
        let description = if saved {
            tr("Eigener Schlüssel")
        } else {
            tr("Gemeinsamer Zugang")
        };
        let action = if saved {
            tr("Schlüssel verwalten")
        } else {
            tr("Eigenen Schlüssel nutzen")
        };
        let config = item.clone();
        content = content.when(i > 0, |d| d.child(divider())).child(
            decorated_row(Some(Glyph::Server), text(item, "name"), description).child(launch(
                format!("provider-key-{i}"),
                action,
                move || providers::personal_key(&config),
            )),
        );
    }
    for (i, item) in primary.then_some(config).into_iter().chain(own).enumerate() {
        let detail = if item["locked"] == true {
            tr("Von der Serverumgebung verwaltet")
        } else if global {
            text(item, "model")
        } else {
            tr("Eigene Verbindung")
        };
        let config = item.clone();
        let mut item_row = decorated_row(Some(Glyph::Link), text(item, "name"), detail);
        if global {
            let source = json!({"id":item["providerId"],"name":item["name"],"kind":item["kind"]});
            item_row = item_row.child(launch(
                format!("provider-catalog-{i}"),
                tr("Katalog öffnen"),
                move || models::browse(&source),
            ));
        }
        if item["locked"] != true {
            item_row = item_row.child(launch(
                format!("provider-edit-{i}"),
                tr("Verwalten"),
                move || providers::edit(&config),
            ));
        }
        content = content
            .when(i > 0 || !shared.is_empty(), |d| d.child(divider()))
            .child(item_row);
    }
    let mut content = group(header, content);
    if !global {
        content = content.child(info(tr(
            "Private Chats nutzen immer den Zugang der Administration.",
        )));
    }
    content
}

impl Preferences {
    pub(super) fn models(
        &self,
        route: SettingsRoute,
        narrow: bool,
        cx: &mut Context<Workspace>,
    ) -> gpui_kit::Div {
        let key = if route.global {
            "modelServer"
        } else {
            "personalProviders"
        };
        page()
            .child(self.block("modelPresetPolicy", cx, |data, _| {
                stack()
                    .gap_8()
                    .child(defaults(data, route.global, narrow))
                    .when(route.global, |d| d.child(releases(data, route)))
            }))
            .child(self.block(key, cx, |data, _| connections(data, route)))
    }
}
