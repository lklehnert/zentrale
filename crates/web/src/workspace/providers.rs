//! The same connection editor serves both account scopes.
use super::*;
use forms::{append, load, rows, text};

fn row(root: &web_sys::Element, item: &Value, detail: &str, open: impl Fn() + 'static) {
    let card = append(root, "article", "");
    card.set_attribute("data-provider-account", "").unwrap();
    let header = append(&card, "header", "");
    let title = append(&header, "div", "");
    append(&title, "h2", text(item, "name"));
    append(&title, "small", detail);
    menu::button(&header, tr("Bearbeiten"), open);
}

pub(super) fn personal() {
    load("personalProviders", json!({}), |data| {
        let sources = rows(&data, "personalProviders");
        let connections = &data["connections"];
        let mut form = Form::new(tr("Meine Anbieter"), tr("Schließen"), "", json!({}));
        if connections["locked"] != true {
            form = form.secondary(tr("Anbieter hinzufügen"), || {
                edit_server(&json!({"create":true,"personal":true}));
            });
        }
        let root = form.preview("div");
        let own = rows(connections, "additional");
        if !own.is_empty() {
            append(&root, "h3", tr("Eigene Verbindungen"));
            for item in own {
                let edit = item.clone();
                row(&root, item, text(item, "model"), move || edit_server(&edit));
            }
        }
        if !sources.is_empty() {
            append(&root, "h3", tr("Globale Verbindungen"));
        } else if own.is_empty() && connections["locked"] == true {
            append(&root, "p", tr("Keine Modelle für diese Auswahl verfügbar."));
        }
        for item in sources {
            let config = item.clone();
            let key = if item["hasKey"] == true {
                tr("Eigener Schlüssel")
            } else {
                tr("Globaler Standard")
            };
            row(
                &root,
                item,
                &format!("{} · {key}", text(item, "origin")),
                move || personal_key(&config),
            );
        }
    })
}

fn personal_key(config: &Value) {
    let args = json!({"providerId":config["providerId"],"destination":config["destination"]});
    let mut form=Form::new(text(config,"name"),tr("Speichern"),"savePersonalProvider",args.clone())
        .note(text(config,"origin"))
        .note(tr("Dein Schlüssel gilt für reguläre Chats, Nebenfragen und Modellwerkzeuge dieses Anbieters. Private Chats verwenden den globalen Zugang."))
        .field("key",tr("API-Schlüssel"),"password","");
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
            .show(|_| personal())
        });
    }
    form.show(|_| personal())
}

pub(super) fn server() {
    load("modelServer", json!({}), |data| {
        let config = &data["modelServer"];
        if config["locked"] == true
            || (text(config, "url").is_empty() && rows(config, "additional").is_empty())
        {
            return edit_server(config);
        }
        let root = Form::new(tr("Globale Anbieter"), tr("Schließen"), "", json!({})).preview("div");
        let primary_missing = text(config, "url").is_empty();
        for item in std::iter::once(config).chain(rows(config, "additional")) {
            if text(item, "url").is_empty() {
                continue;
            }
            let edit = item.clone();
            row(&root, item, text(item, "model"), move || edit_server(&edit));
        }
        let new = if primary_missing {
            config.clone()
        } else {
            json!({"create":true})
        };
        let actions = append(&root, "div", "");
        actions.set_class_name("actions");
        menu::button(&actions, tr("Anbieter hinzufügen"), move || {
            edit_server(&new)
        });
        menu::button(&actions, tr("Modellfreigaben"), || {
            models::releases::open(false)
        });
    })
}

fn edit_server(config: &Value) {
    let title = tr("Modellserver");
    let source = json!({"id":config["providerId"],"name":config["name"],"kind":config["kind"]});
    let catalog = move || models::browse(&source);
    if config["locked"] == true {
        return Form::new(title, tr("Schließen"), "", json!({}))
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
    let mut form = Form::new(title, tr("Speichern"), "saveModelServer", vars.clone()).field(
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
        let addresses = append(&url.parent_element().unwrap(), "datalist", "");
        addresses.set_id("model-server-addresses");
        url.set_attribute("list", "model-server-addresses").unwrap();
        for kind in ["venice", "tinfoil", "chutes", "nearai"] {
            let profile = zentrale_engine::provider::profile(kind).unwrap();
            let option = append(&addresses, "option", profile.name);
            option
                .set_attribute("value", &format!("{}/chat/completions", profile.endpoint))
                .unwrap();
        }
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
        vars["disconnect"] = true.into();
        form = form.secondary(tr("Modellkatalog"), catalog).secondary(
            tr("Verbindung trennen"),
            move || {
                Form::new(
                    tr("Verbindung trennen?"),
                    tr("Trennen"),
                    "saveModelServer",
                    vars.clone(),
                )
                .note(tr(
                    "Der Zugang wird gelöscht. Bestehende Unterhaltungen bleiben erhalten.",
                ))
                .show(move |_| if personal_scope { personal() } else { server() })
            },
        );
    }
    form.show(move |_| {
        if personal_scope {
            personal()
        } else {
            models::releases::open(false)
        }
    });
}
