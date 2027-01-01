//! The same connection editor serves both account scopes.
use super::*;
use forms::{append, load, rows, text};
use settings::{connection_list, connection_row};
mod login;

pub(super) fn personal() {
    load("personalProviders", json!({}), |data| {
        let sources = rows(&data, "personalProviders");
        let connections = &data["connections"];
        let own = rows(connections, "additional");
        let root = connection_list(tr("Meine Anbieter"));
        if connections["locked"] != true {
            let actions = append(&root, "div", "");
            actions.set_class_name("actions");
            add_button(&actions, tr("Anbieter hinzufügen"), || {
                forms::close();
                connect(&json!({"create":true,"personal":true}));
            });
            if !own.iter().any(|entry| entry["chatgpt"] == true) {
                menu::button(&actions, tr("ChatGPT verbinden"), || pair_chatgpt(true));
            }
        }
        if !own.is_empty() {
            let personal = append(&root, "section", "");
            append(&personal, "h2", tr("Eigene Verbindungen"));
            for item in own {
                let config = item.clone();
                let name = text(item, "name");
                let actions =
                    connection_row(&personal, name, text(item, "model"), move || edit(&config));
                let config = item.clone();
                let remove = menu::button(&actions, "", move || disconnect(&config));
                let label = tr("Verbindung trennen");
                let _ = remove.set_attribute("data-variant", "quiet");
                form_icon(&remove, Glyph::Trash, label, &format!("{label}, {name}"));
            }
        }
        if sources.is_empty() && own.is_empty() && connections["locked"] == true {
            append(&root, "p", tr("Keine Modelle für diese Auswahl verfügbar."));
        }
        for item in sources {
            let config = item.clone();
            let key = if item["hasKey"] == true {
                tr("Eigener Schlüssel")
            } else {
                tr("Globaler Standard")
            };
            connection_row(
                &root,
                text(item, "name"),
                &format!("{}, {key}", text(item, "origin")),
                move || personal_key(&config),
            );
        }
    })
}

pub(super) fn personal_key(config: &Value) {
    let args = json!({"providerId":config["providerId"],"destination":config["destination"]});
    let mut form = Form::new(tr("Eigener API-Schlüssel"),tr("Speichern"),"savePersonalProvider",args.clone())
        .note(&format!("{} · {}",text(config,"name"),text(config,"origin")))
        .field("key",tr("API-Schlüssel"),"password","")
        .placeholder("key",tr("Schlüssel einfügen"))
        .note(tr("Gilt für reguläre Chats, Nebenfragen und Modellwerkzeuge. Private Chats nutzen weiterhin den globalen Zugang."));
    form.control::<web_sys::HtmlInputElement>("key")
        .set_autocomplete("off");
    if config["hasKey"] == true {
        form = form.secondary(tr("Gespeicherten Schlüssel entfernen"), move || {
            let mut vars = args.clone();
            vars["remove"] = true.into();
            Form::new(
                tr("Globalen Zugang verwenden?"),
                tr("Entfernen"),
                "savePersonalProvider",
                vars,
            )
            .note(tr("Dein gespeicherter API-Schlüssel wird entfernt. Künftig nutzt du für diesen Anbieter wieder den gemeinsamen Zugang."))
            .show(|_| return_to_list(true))
        });
    }
    if forms::in_settings() {
        form = form.on_dismiss(personal);
    }
    form.show(|_| return_to_list(true))
}

pub(super) fn server() {
    load("modelServer", json!({}), |data| {
        let config = &data["modelServer"];
        if config["locked"] == true {
            return edit_server(config);
        }
        let root = connection_list(tr("Globale Anbieter"));
        let primary_missing = text(config, "url").is_empty();
        let new = if primary_missing {
            config.clone()
        } else {
            json!({"create":true})
        };
        let actions = append(&root, "div", "");
        actions.set_class_name("actions");
        add_button(&actions, tr("Anbieter hinzufügen"), move || {
            forms::close();
            connect(&new);
        });
        if !rows(config, "additional")
            .iter()
            .any(|entry| entry["chatgpt"] == true)
        {
            menu::button(&actions, tr("ChatGPT verbinden"), || pair_chatgpt(false));
        }
        if !forms::in_settings() {
            menu::button(&actions, tr("Modellfreigaben"), || {
                forms::close();
                models::releases::open(false)
            });
        }
        for item in std::iter::once(config).chain(rows(config, "additional")) {
            if text(item, "url").is_empty() {
                continue;
            }
            let config = item.clone();
            connection_row(&root, text(item, "name"), text(item, "model"), move || {
                edit(&config)
            });
        }
    })
}

pub(super) fn edit(config: &Value) {
    if config["chatgpt"] == true {
        let personal = config["personal"] == true;
        let source = json!({"id":config["providerId"],"name":config["name"],"kind":config["kind"]});
        let connection = config.clone();
        Form::new("ChatGPT", tr("Schließen"), "", json!({}))
            .secondary(tr("Erneut anmelden"), move || pair_chatgpt(personal))
            .secondary(tr("Modellkatalog"), move || models::browse(&source))
            .secondary(tr("Verbindung trennen"), move || disconnect(&connection))
            .save();
    } else if config["official"] == true {
        connect(config)
    } else {
        edit_server(config)
    }
}

fn disconnect(config: &Value) {
    let personal_scope = config["personal"] == true;
    let refresh = move || return_to_list(personal_scope);
    let args = json!({
        "providerId":config["providerId"],
        "destination":config["destination"],
        "personal":personal_scope,
        "disconnect":true
    });
    Form::new(
        tr("Verbindung trennen?"),
        tr("Trennen"),
        "saveModelServer",
        args,
    )
    .note(text(config, "name"))
    .note(tr(
        "Der Zugang wird gelöscht. Bestehende Unterhaltungen bleiben erhalten.",
    ))
    .on_dismiss(refresh)
    .show(move |_| refresh());
}

pub(super) fn pair_chatgpt(personal: bool) {
    forms::close();
    load(
        "beginChatGptLogin",
        json!({"personal":personal}),
        move |data| {
            let code = text(&data["beginChatGptLogin"], "code");
            let mut form = Form::new(tr("ChatGPT verbinden"), tr("Schließen"), "", json!({}))
            .note(if personal { tr("Persönliche Verbindung") } else { tr("Globale Verbindung") })
            .note(tr("Führe das Skript auf deinem eigenen Rechner aus. Gib die Zentrale-Adresse und den Einmalcode ein. Melde dich anschließend im Browser bei ChatGPT an."))
            .note("python3 scripts/connect-chatgpt.py")
            .note(tr("Der Einmalcode ist zehn Minuten gültig."))
            .field("code", tr("Einmalcode"), "text", code);
            let input = form.control::<web_sys::HtmlInputElement>("code");
            input.set_read_only(true);
            form = form.secondary(tr("Fertig"), move || {
                forms::close();
                return_to_list(personal)
            });
            form.save();
        },
    );
}

pub(super) fn connect(config: &Value) {
    let existing = !text(config, "url").is_empty();
    let personal = config["personal"] == true;
    let mut args = if config["create"] == true {
        json!({"create":true,"personal":personal})
    } else {
        json!({"providerId":config["providerId"],"destination":config["destination"],"personal":personal})
    };
    if existing {
        args["preset"] = config["kind"].clone();
    }
    let login = args.clone();
    let mut form = Form::new(
        if existing {
            text(config, "name")
        } else {
            tr("Anbieter hinzufügen")
        },
        if existing {
            tr("Speichern")
        } else {
            tr("Verbinden")
        },
        "saveModelServer",
        args,
    );
    if !existing {
        form = form.select(
            "preset",
            tr("Anbieter"),
            zentrale_engine::provider::CHAT_PROVIDERS
                .iter()
                .map(|kind| {
                    let profile = zentrale_engine::provider::profile(kind).unwrap();
                    (profile.name.to_owned(), json!(kind))
                }),
            &Value::Null,
        );
    }
    login::button(&form, login, existing);
    let keep_key = config["hasKey"] == true;
    form = form.field(
        "key",
        tr("API-Schlüssel"),
        if keep_key { "password?" } else { "password" },
        "",
    );
    form.control::<web_sys::HtmlInputElement>("key")
        .set_autocomplete("off");
    if keep_key {
        form = form.note(tr(
            "Leer lassen, um den gespeicherten Schlüssel zu behalten.",
        ));
    }
    let details = config.clone();
    form = form.secondary(
        if !personal && !existing {
            tr("Eigener Endpunkt")
        } else {
            tr("Erweiterte Einstellungen")
        },
        move || edit_server(&details),
    );
    if existing {
        let source = json!({"id":config["providerId"],"name":config["name"],"kind":config["kind"]});
        form = form.secondary(tr("Modellkatalog"), move || models::browse(&source));
    }
    if forms::in_settings() {
        form = form.on_dismiss(move || return_to_list(personal));
    }
    form.show(move |result| {
        if existing {
            return_to_list(personal)
        } else {
            models::discover(&result["saveModelServer"], personal)
        }
    });
}

fn edit_server(config: &Value) {
    let title = if !text(config, "name").is_empty() && !text(config, "url").is_empty() {
        text(config, "name")
    } else {
        tr("Modellserver")
    };
    let source = json!({"id":config["providerId"],"name":config["name"],"kind":config["kind"]});
    let catalog = move || models::browse(&source);
    if config["locked"] == true {
        return Form::new(title, tr("Schließen"), "", json!({}))
            .settings_page()
            .note(text(config, "name"))
            .note(text(config, "model"))
            .note(tr("Die Serverumgebung verwaltet diese Verbindung."))
            .secondary(tr("Modellkatalog"), catalog)
            .secondary(tr("Modellfreigaben"), || models::releases::open(false))
            .save();
    }
    let destination = config["destination"].clone();
    let provider = config["providerId"].clone();
    let create = config["create"] == true;
    let personal_scope = config["personal"] == true;
    let mut vars = if create {
        json!({"create":true})
    } else {
        json!({"providerId":provider,"destination":destination})
    };
    if personal_scope {
        vars["personal"] = true.into();
    }
    let mut form = Form::new(title, tr("Speichern"), "saveModelServer", vars).field(
        "label",
        tr("Anzeigename"),
        if personal_scope || provider == "native" {
            "text?"
        } else {
            "text"
        },
        text(config, "label"),
    );
    if personal_scope {
        let options = zentrale_engine::provider::CHAT_PROVIDERS
            .iter()
            .map(|kind| {
                let profile = zentrale_engine::provider::profile(kind).unwrap();
                (
                    profile.name.into(),
                    json!(format!("{}/chat/completions", profile.endpoint)),
                )
            });
        form = form.select("url", tr("Anbieter"), options, &config["url"]);
    } else {
        form = form.field(
            "url",
            tr("Chat-Completions-Adresse"),
            "url",
            text(config, "url"),
        );
        let url: web_sys::HtmlInputElement = form.control("url");
        url.set_placeholder("https://…/v1/chat/completions");
    }
    form = form
        .field("model", tr("Standardmodell"), "text", text(config, "model"))
        .field(
            "key",
            tr("API-Schlüssel"),
            if personal_scope && create {
                "password"
            } else {
                "password?"
            },
            "",
        );
    form.control::<web_sys::HtmlInputElement>("key")
        .set_autocomplete("off");
    if config["hasKey"] == true {
        form = form.note(tr(
            "Leer lassen, um den bisherigen Schlüssel für dieselbe Adresse zu behalten.",
        ));
        if !personal_scope {
            form = form.check("removeKey", tr("Gespeicherten Schlüssel entfernen"), false);
        }
    }
    form = form
        .list(
            "models",
            tr("Weitere Modell-IDs (kommagetrennt)"),
            &config["models"],
        )
        .note(tr("Der Modellkatalog zeigt den TEE-Schutz pro Modell."));
    if !text(config, "url").is_empty() {
        let connection = config.clone();
        form = form
            .secondary(tr("Modellkatalog"), catalog)
            .secondary(tr("Verbindung trennen"), move || disconnect(&connection));
    }
    if forms::in_settings() {
        form = form.on_dismiss(move || return_to_list(personal_scope));
    }
    form.show(move |_| {
        if personal_scope {
            return_to_list(true)
        } else {
            models::releases::open(false)
        }
    });
}

fn return_to_list(personal_scope: bool) {
    if forms::return_to_list() {
        if personal_scope { personal() } else { server() }
    }
}
