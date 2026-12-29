use super::*;
use forms::{load, rows, text};

const SAVE: &str = "setConversationModel";
const CHOICES: &str = "modelOptions";

pub(super) mod releases;

impl Workspace {
    pub(super) fn model(&mut self, role: &'static str) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        conversation(&agent.id, &agent.project_id, role);
    }
}

pub(super) fn conversation(id: &str, project: &str, role: &str) {
    let target = json!({"agentId":id,"projectId":project,"role":role});
    let project = project.to_owned();
    load(CHOICES, target.clone(), move |data| {
        picker(data, target, project)
    });
}

fn saved(target: &Value) {
    if target["projectId"].is_string() {
        conversation(
            text(target, "agentId"),
            text(target, "projectId"),
            text(target, "role"),
        );
    }
}

pub(super) fn reference(choice: &Value) -> Value {
    json!({"modelId":choice["modelId"],"providerId":choice["providerId"]})
}

fn describe(choice: &Value, with_effort: bool) -> String {
    let mut parts = Vec::new();
    for key in ["displayName", "modelId", "providerName", "reasoningLevel"] {
        if key == "reasoningLevel" && !with_effort {
            continue;
        }
        let value = text(choice, key);
        if !value.is_empty() && !parts.contains(&value) {
            parts.push(value)
        }
    }
    if text(choice, "providerName").is_empty() {
        parts.push(text(choice, "providerId"))
    }
    if choice["personal"] == true {
        parts.push(tr("Persönlich"));
    }
    parts.push(trust(text(choice, "providerKind"), text(choice, "modelId")).label);
    parts.join(", ")
}

fn model_label(choice: &Value) -> String {
    let id = text(choice, "modelId");
    let title = choice["displayName"]
        .as_str()
        .filter(|name| !name.is_empty())
        .unwrap_or(id);
    let provider = choice["providerName"]
        .as_str()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| text(choice, "providerId"));
    [zentrale_transcript::model_title(title), provider]
        .into_iter()
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn metadata(model: &Value) {
    let title = format!(
        "{}, {}",
        tr("Modell-Metadaten ergänzen"),
        text(model, "name")
    );
    let mut form = Form::new(
        &title,
        tr("Speichern"),
        "saveModelMetadata",
        json!({"providerId":model["providerId"],"modelId":model["id"]}),
    )
    .field(
        "input.contextWindow",
        tr("Kontextfenster (Tokens)"),
        "tokens",
        &model["contextWindow"].to_string(),
    );
    let size: web_sys::HtmlInputElement = form.control("input.contextWindow");
    size.set_min("1024");
    size.set_max("10000000");
    for (field, key, title) in [
        ("input.inputPrice", "inputPrice", "Input"),
        ("input.outputPrice", "outputPrice", "Output"),
        ("input.cachedPrice", "cachedPrice", tr("Cache")),
    ] {
        let label = format!("{title}: {}", tr("USD / 1 Mio. Tokens"));
        form = form.field(field, &label, "number?", &model[key].to_string());
    }
    form.check(
        "input.pricesKnown",
        tr("Diese Preise für Kostenschätzungen verwenden"),
        model["pricesKnown"] == true,
    )
    .save();
}

pub(super) fn private_settings() {
    service_model(
        "privateChatSettings",
        "savePrivateChatSettings",
        tr("Private Chats"),
        tr(
            "Dieses Modell gilt für alle privaten Chats. VPN oder Tor ist erforderlich. Es gibt keinen automatischen Anbieterwechsel.",
        ),
    )
}

pub(super) fn humanizer() {
    load("humanizerSettings", json!({}), move |data| {
        let form = Form::new("Humanizer", tr("Speichern"), "setHumanizer", json!({}))
            .settings_page()
            .note(tr(
                "Der Humanizer sendet freigegebene Textstellen an den gewählten Anbieter.",
            ))
            .secondary(tr("Smaug-Endpunkt"), smaug);
        select_released(form, &data, Some((tr("Ausgeschaltet"), json!({})))).save();
    });
}

fn smaug() {
    load("smaugSettings", json!({}), |data| {
        let saved = &data["smaugSettings"];
        let form = Form::new("Smaug", tr("Speichern"), "saveSmaugSettings", json!({}))
            .field(
                "url",
                tr("HTTPS-Adresse des Smaug-Endpunkts"),
                "blank",
                text(saved, "url"),
            )
            .select(
                "auth",
                tr("Anmeldung"),
                settings::pick(&[
                    (tr("Ohne Anmeldung"), "none"),
                    ("Bearer", "bearer"),
                    ("Modal Proxy Token", "modal"),
                ]),
                if saved["active"] == true {
                    &saved["auth"]
                } else {
                    &Value::Null
                },
            )
            .field("key", "Token", "password?", "")
            .field("secret", "Modal Proxy Secret", "password?", "")
            .note(tr("Eine leere Adresse schaltet den Smaug-Endpunkt aus."));
        let mode: web_sys::HtmlSelectElement = form.control("auth");
        let key: web_sys::HtmlInputElement = form.control("key");
        let secret: web_sys::HtmlInputElement = form.control("secret");
        let toggle = move |mode: &web_sys::HtmlSelectElement| {
            for (field, show) in [
                (&key, mode.selected_index() != 0),
                (&secret, mode.selected_index() == 2),
            ] {
                field
                    .parent_element()
                    .unwrap()
                    .dyn_into::<web_sys::HtmlElement>()
                    .unwrap()
                    .set_hidden(!show);
                if !show {
                    field.set_value("");
                }
            }
        };
        toggle(&mode);
        let change = Closure::<dyn Fn(web_sys::Event)>::new(move |event: web_sys::Event| {
            toggle(&event.target().unwrap().unchecked_into());
        });
        mode.set_onchange(Some(change.into_js_value().unchecked_ref()));
        form.save();
    });
}

fn service_model(
    query: &'static str,
    save: &'static str,
    title: &'static str,
    details: &'static str,
) {
    load(query, json!({}), move |data| {
        let form = Form::new(title, tr("Speichern"), save, json!({}))
            .settings_page()
            .note(details);
        select_released(form, &data, Some((tr("Ausgeschaltet"), json!({})))).save();
    });
}

pub(super) fn select_released(form: Form, data: &Value, default: Option<(&str, Value)>) -> Form {
    let compact = form.controls.has_attribute("data-command-picker");
    let mut choices = Vec::new();
    if let Some((label, value)) = default {
        choices.push((label.to_owned(), value));
    }
    let models = rows(data, "choices");
    let single_provider = models.first().filter(|first| {
        models
            .iter()
            .all(|m| m["providerId"] == first["providerId"])
    });
    for model in models {
        choices.push((
            if compact {
                model_label(model)
            } else if single_provider.is_some() && text(model, "providerKind") != "venice" {
                text(model, "modelId").to_owned()
            } else {
                describe(model, false)
            },
            reference(model),
        ));
    }
    let search = choices.len() > 6;
    let form = form
        .select("choice", tr("Modell"), choices, &data["choice"])
        .picker_options("choice", |option, reference| {
            if let Some(model) = models
                .iter()
                .find(|m| zentrale_engine::models::same(m, reference))
            {
                choice_trust(model).option_trailing(option);
            }
        })
        .picker_terms("choice", |model| text(model, "modelId"));
    let form = if let Some(provider) = single_provider.filter(|_| !compact) {
        form.note(&format!(
            "{}, {}",
            text(provider, "providerName"),
            trust(text(provider, "providerKind"), "").label
        ))
    } else {
        form
    };
    if search {
        form.searchable("choice", tr("Modelle suchen"))
    } else {
        form
    }
}

fn picker(data: Value, target: Value, project: String) {
    use zentrale_engine::models::same;
    let role = text(&target, "role");
    let review = role == "approver";
    let presets = &data["conversationModelPresets"];
    let current = &data["conversationModels"][role];
    let mut options = Vec::new();
    let mut selection = Value::Null;
    for choice in presets.as_array().into_iter().flatten() {
        let mut item = choice.clone();
        let selected = same(choice, current);
        if selected {
            item["reasoningLevel"] = current["reasoningLevel"].clone();
            selection = item.clone();
        } else if review {
            item["reasoningLevel"] = json!("low");
        }
        options.push((
            if forms::inline() {
                model_label(&item)
            } else {
                describe(&item, review)
            },
            item,
        ));
    }
    for provider in rows(&data, "modelProviders") {
        if !presets.is_null() && provider["personal"] != true {
            continue;
        }
        let mut label = format!(
            "{}, {}",
            if provider["personal"] == true {
                tr("Persönlich")
            } else {
                tr("Katalog")
            },
            text(provider, "name"),
        );
        if !forms::inline() {
            label.push_str(&format!(", {}", trust(text(provider, "kind"), "").label));
        }
        options.push((label, provider.clone()));
    }
    if review {
        options.push((
            tr("Gesprächsmodell mit wenig Denkaufwand verwenden").into(),
            json!({"auto":true}),
        ));
    }
    let title = tr("Modelle der Unterhaltung");
    if options.is_empty() {
        actions::inspect(title, tr("Keine Modelle für diese Auswahl verfügbar."));
        return;
    }
    let mut form = Form::new(
        title,
        if review || !rows(&data, "modelProviders").is_empty() {
            tr("Weiter")
        } else {
            tr("Übernehmen")
        },
        "",
        json!({}),
    )
    .compact_picker(tr("Modelle suchen"));
    if !forms::inline() {
        let heading = if review {
            tr("Aktives Prüfmodell")
        } else {
            tr("Aktives Modell")
        };
        let group = forms::append(&form.controls, "section", "");
        group.set_attribute("role", "group").unwrap();
        group.set_attribute("aria-label", heading).unwrap();
        forms::append(&group, "strong", heading);
        let summary = if text(current, "modelId").is_empty() {
            tr("Gesprächsstandard").to_owned()
        } else {
            describe(current, review)
        };
        forms::append(&group, "p", &summary);
        let (button, next) = if review {
            (tr("Gesprächsmodell"), "main")
        } else {
            (tr("Prüfmodell"), "approver")
        };
        let id = text(&target, "agentId").to_owned();
        let group = project.clone();
        form = form.secondary(button, move || conversation(&id, &group, next));
    }
    let current = current.clone();
    form.select(
        "source",
        if rows(&data, "modelProviders").is_empty() {
            tr("Modell")
        } else {
            tr("Modell oder Katalog")
        },
        options,
        &selection,
    )
    .picker_options("source", |option, choice| {
        if choice["auto"] != true {
            choice_trust(choice).option_trailing(option);
        }
    })
    .picker_terms("source", |model| text(model, "modelId"))
    .searchable(
        "source",
        crate::appearance::variant("Modelle suchen", "Find models"),
    )
    .show(move |mut args| {
        let source = args["source"].take();
        if source["auto"] == true {
            let mut vars = target.clone();
            vars["choice"] = json!({"providerId":"","modelId":"","reasoningLevel":""});
            Form::new(
                tr("Automatische Prüfung"),
                tr("Übernehmen"),
                SAVE,
                vars.clone(),
            )
            .note(tr(
                "Das Prüfmodell folgt dem Gesprächsmodell mit wenig Denkaufwand.",
            ))
            .show(move |_| saved(&vars));
        } else if source["modelId"].is_string() {
            choose_model(target.clone(), &source);
        } else {
            let mut next = target.clone();
            next["current"] = current.clone();
            search(&source, &project, next);
        }
    });
}

mod browser;
mod catalog;
pub(super) use browser::{browse, discover};

fn search(source: &Value, project: &str, target: Value) {
    catalog::open(vec![source.clone()], project, target)
}

pub(super) struct Trust {
    pub label: &'static str,
    pub tone: Tone,
    pub glyph: Glyph,
}

impl Trust {
    pub fn parts(&self) -> Vec<(&'static str, Option<&'static str>)> {
        let terms = [
            (
                "e2ee",
                tr(
                    "Ende-zu-Ende-Verschlüsselung schützt Anfrage und Antwort bis zur geschützten Umgebung des Modells.",
                ),
            ),
            (
                "tee",
                tr(
                    "Eine TEE ist eine durch Hardware abgeschirmte Umgebung. Sie schützt Daten auch während der Verarbeitung.",
                ),
            ),
            (
                "gateway",
                tr(
                    "Ein Gateway nimmt Anfragen entgegen und leitet sie an den Modellserver weiter.",
                ),
            ),
            (
                tr("inferenz"),
                tr(
                    "Bei der Inferenz verarbeitet ein trainiertes Modell die Eingabe und erzeugt eine Antwort.",
                ),
            ),
        ];
        let lower = self.label.to_ascii_lowercase();
        let mut at = 0;
        let mut parts = Vec::new();
        while let Some((start, len, help)) = terms
            .iter()
            .filter_map(|(term, help)| {
                lower[at..]
                    .find(term)
                    .map(|pos| (at + pos, term.len(), *help))
            })
            .min_by_key(|part| part.0)
        {
            if at < start {
                parts.push((&self.label[at..start], None));
            }
            at = start + len;
            parts.push((&self.label[start..at], Some(help)));
        }
        if at < self.label.len() {
            parts.push((&self.label[at..], None));
        }
        parts
    }

    fn append_label(&self, parent: &web_sys::Element) {
        forms::append_explained_text(parent, self.parts());
    }

    fn option_trailing(&self, option: &web_sys::Element) {
        forms::set_picker_trailing(option, &self.parts(), self.tone);
    }
}

fn choice_trust(choice: &Value) -> Trust {
    let kind = choice["providerKind"]
        .as_str()
        .unwrap_or_else(|| text(choice, "kind"));
    trust(kind, text(choice, "modelId"))
}

pub(super) fn trust(kind: &str, model: &str) -> Trust {
    let (label, tone, glyph) = match zentrale_engine::provider::verified(kind, model) {
        Some("nearai" | "venice") => ("E2EE-Inferenz", (0x177658, 0x81d8ac), Glyph::Lock),
        Some("redpill") => (
            "TEE-Inferenz via TEE-Gateway",
            (0x74531b, 0xffdb92),
            Glyph::ShieldAlert,
        ),
        Some(_) => ("TEE-Prüfung erforderlich", ACCENT, Glyph::ShieldAlert),
        None if kind == "venice" && model.is_empty() => {
            ("Schutz je nach Modell", MUTED, Glyph::ShieldAlert)
        }
        None if kind == "openrouter" && model.ends_with(":tee") => (
            "TEE-Inferenz via Gateway",
            (0x74531b, 0xffdb92),
            Glyph::ShieldAlert,
        ),
        None => ("Ohne TEE", (0x9b4424, 0xffac99), Glyph::ShieldAlert),
    };
    Trust {
        label: tr(label),
        tone,
        glyph,
    }
}

impl Form {
    fn effort(self, field: &'static str, label: &str, choice: &Value) -> Self {
        let levels = rows(choice, "reasoningLevels");
        let mut options: Vec<_> = levels
            .iter()
            .filter_map(|v| v.as_str())
            .filter(|v| !v.is_empty())
            .map(|level| (level.to_string(), json!(level)))
            .collect();
        if options.is_empty() {
            options.extend(
                std::iter::once((tr("Provider-Standard").into(), json!("default")))
                    .chain(zentrale_engine::effort::LEVELS.map(|l| (l.to_string(), json!(l)))),
            );
        }
        let requested = text(choice, "reasoningLevel");
        let supported = levels
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" ");
        let current = zentrale_engine::effort::resolve("", "", &supported, requested, false);
        let initial = json!(current);
        self.select(field, label, options, &initial)
    }
}

fn choose_model(mut target: Value, choice: &Value) {
    if target["title"].is_string() {
        return catalog::draft(&target, choice);
    }
    target["choice"] = reference(choice);
    if target["role"] == "approver" {
        Form::new(
            tr("Automatische Prüfung"),
            tr("Übernehmen"),
            SAVE,
            target.clone(),
        )
        .compact_picker(tr("Denkstufe suchen"))
        .effort("choice.reasoningLevel", tr("Stufe"), choice)
        .show(move |_| saved(&target));
        return;
    }
    if choice["reasoningLevel"].is_string() {
        target["choice"]["reasoningLevel"] = choice["reasoningLevel"].clone();
    }
    if choice["confirmDestination"].is_string() {
        target["confirmDestination"] = choice["confirmDestination"].clone();
        Form::new(tr("Modell wählen"), tr("Anbieter wechseln"), SAVE, target)
            .note(&describe(choice, false))
            .note(tr("Bei der nächsten Nachricht erhält der neue Anbieter den bisherigen Gesprächsverlauf und verwendete Anhänge."))
            .save();
    } else {
        forms::load(SAVE, target, |_| {});
    }
}

fn thinking_form(query: &'static str, args: Value, choice: &Value) -> Form {
    Form::new(tr("Denkaufwand"), tr("Übernehmen"), query, args)
        .compact_picker(tr("Denkstufe suchen"))
        .effort("choice.reasoningLevel", tr("Stufe"), choice)
}

impl Workspace {
    pub(super) fn thinking(&mut self) {
        if let Some(private) = &self.private {
            let session = &private.session;
            let send = private.control();
            let choice = json!({"reasoningLevels":session.levels,"reasoningLevel":session.effort});
            Form::new(tr("Denkaufwand"), tr("Übernehmen"), "", json!({}))
                .compact_picker(tr("Denkstufe suchen"))
                .effort("effort", tr("Stufe"), &choice)
                .show(move |selection| send(json!({"type":"thinking","text":selection["effort"]})));
            return;
        }
        if self.route == Route::Home || self.private_draft.is_some() {
            let choice = self.home_choice();
            let notify = self.web.notify.clone().unwrap();
            load(self.home_model_query(), json!({}), move |data| {
                let Some(model) = rows(&data, "choices")
                    .iter()
                    .find(|model| zentrale_engine::models::same(&choice, model))
                else {
                    actions::inspect(
                        tr("Denkaufwand"),
                        tr("Wähle zuerst mit /model ein Modell aus."),
                    );
                    return;
                };
                let mut model = model.clone();
                if choice["reasoningLevel"].is_string() {
                    model["reasoningLevel"] = choice["reasoningLevel"].clone();
                }
                let args = json!({"choice":choice});
                thinking_form("", args, &model).show(move |selection| {
                    notify(Event::HomeModel(selection["choice"].clone()));
                });
            });
            return;
        }
        let Some(agent) = &self.chat.agent else {
            return;
        };
        let agent = agent.id.clone();
        load("conversationModels", json!({"id":agent}), move |data| {
            let model = &data["conversationModels"]["main"];
            if text(model, "modelId").is_empty() {
                super::actions::inspect(
                    tr("Denkaufwand"),
                    tr("Wähle zuerst mit /model ein Modell aus."),
                );
                return;
            }
            thinking_form(
                "setConversationThinking",
                json!({"id":agent,"choice":reference(model)}),
                model,
            )
            .save();
        });
    }
}
