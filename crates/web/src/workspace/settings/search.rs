use super::*;
use forms::append;

const SAVE: &str = "saveWebSettings";
const PROVIDERS: [(&str, &str); 4] = [
    ("Brave", "brave"),
    ("SearXNG", "searxng"),
    ("Parallel (EU, ZDR)", "parallel"),
    ("Tinfoil (TEE)", "tinfoil"),
];

pub(in crate::workspace) fn open() {
    load("webSettings", json!({"includeProviders":true}), |data| {
        let state = &data["webSettings"];
        let profiles = rows(state, "providers");
        let selected = text(state, "provider");
        let mut choices = pick(&[("DuckDuckGo", "duckduckgo")]);
        let mut add = Vec::new();
        let form = Form::new(
            tr("Websuche"),
            tr("Speichern"),
            SAVE,
            json!({"action":"activate"}),
        )
        .settings_page();
        let list = append(&form.controls, "section", "");
        list.set_class_name("connection-list search-provider-list");
        let head = append(&list, "div", "");
        head.set_class_name("actions");
        append(&head, "h2", tr("Konfigurierte Suchanbieter"));
        for (name, provider) in PROVIDERS {
            let Some(profile) = profiles.iter().find(|row| row["provider"] == provider) else {
                add.push((name.to_owned(), json!(provider)));
                continue;
            };
            let ready = provider == "searxng" || profile["keySet"] == true;
            if ready || selected == provider {
                choices.push((name.to_owned(), json!(provider)));
            }
            let detail = match provider {
                _ if !ready => tr("API-Schlüssel fehlt"),
                "searxng" => text(profile, "endpoint"),
                "parallel" if profile["fast"] != false => tr("Fast-Modus"),
                _ => "",
            };
            let profile = profile.clone();
            let active = selected == provider;
            connection_row(&list, name, detail, move || {
                forms::close();
                edit(name, provider, Some(&profile), active);
            });
        }
        if !add.is_empty() {
            let button = Form::button(&head, tr("Suchanbieter hinzufügen"), move || {
                let add = add.clone();
                forms::close();
                Form::new(tr("Suchanbieter hinzufügen"), tr("Weiter"), "", json!({}))
                    .on_dismiss(open)
                    .choose(tr("Suchanbieter"), add, |choice| {
                        if let Some((name, provider)) = PROVIDERS
                            .iter()
                            .find(|(_, provider)| choice.as_str() == Some(provider))
                        {
                            edit(name, provider, None, false);
                        }
                    });
            });
            let _ = button.set_attribute("data-variant", "accent");
        }
        if profiles.is_empty() {
            append(
                &list,
                "p",
                tr("Keine zusätzlichen Suchanbieter eingerichtet."),
            );
        }
        form.select(
            "provider",
            tr("Aktiver Suchanbieter"),
            choices,
            &state["provider"],
        )
        .note(tr("Suchbegriffe gehen an den ausgewählten Anbieter."))
        .show(|_| open());
    });
}

fn edit(name: &'static str, provider: &'static str, profile: Option<&Value>, active: bool) {
    let saved = profile.unwrap_or(&Value::Null);
    let mut form = Form::new(
        name,
        tr("Speichern"),
        SAVE,
        json!({"provider":provider,"action":"configure"}),
    )
    .on_dismiss(open);
    if provider == "searxng" {
        form = form.field("endpoint", "SearXNG-URL", "url", text(saved, "endpoint"));
    } else {
        let key_saved = saved["keySet"] == true;
        let kind = if key_saved { "password?" } else { "password" };
        form = form.field("key", tr("API-Schlüssel"), kind, "");
        if key_saved {
            form = form.note(tr(
                "Leer lassen, um den vorhandenen API-Schlüssel zu behalten.",
            ));
        }
        if provider == "parallel" {
            form = form.check("fast", tr("Fast-Modus"), saved["fast"] != false);
        }
    }
    if profile.is_some() {
        form = form.secondary(tr("Anbieter entfernen"), move || {
            let mut confirm = Form::new(
                tr("Suchanbieter entfernen?"),
                tr("Entfernen"),
                SAVE,
                json!({"provider":provider,"action":"remove"}),
            )
            .on_dismiss(open)
            .note(name);
            if active {
                confirm = confirm.note(tr("Die Websuche verwendet anschließend DuckDuckGo."));
            }
            confirm.show(|_| open());
        });
    }
    form.show(|_| open());
}
