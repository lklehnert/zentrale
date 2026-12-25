use super::*;
use crate::translation::fill;
use forms::{append, load, rows, text};
use web_sys::Element;
use zentrale_transcript::dom::{activity, section};

pub(super) fn panel(title: &str) -> Element {
    let body = Form::new(title, tr("Schließen"), "", json!({})).preview("section");
    body.set_class_name("preview activity");
    body
}

impl Workspace {
    pub(super) fn review_history(&mut self) {
        let Some(agent) = self.chat.agent.as_ref().filter(|a| a.role == "approver") else {
            return;
        };
        let messages = self
            .chat
            .messages
            .iter()
            .rev()
            .map(|m| {
                let mut item = json!({
                    "id":m.id, "createdAt":m.created_at, "callId":m.call_id,
                    "content":m.content, "role":m.role, "toolName":m.tool_name,
                    "activities":m.activities,"changes":m.changes
                });
                if let Some(cmd) = &m.tool_command {
                    item["arguments"] = json!({"command":cmd});
                }
                item
            })
            .collect();
        let working = agent.status == "running";
        let reviewer = agent.id.clone();
        let show = move |result: Result<Value, String>| {
            let mut data = result.unwrap_or_else(|error| json!({"error":error}));
            data["messages"] = Value::Array(messages);
            data["reviewer"] = json!(reviewer);
            data["working"] = json!(working);
            let host = panel(tr("Freigabeprüfungen"));
            let view = zentrale_transcript::activity::View {
                english: crate::appearance::current().english,
                diagnostics: crate::appearance::current().diagnostics,
            };
            crate::audit::view::show(&host, &data, view)
        };
        if valid_id(&agent.parent_id) {
            forms::load_result(
                crate::audit::view::QUERY,
                json!({"id":agent.parent_id}),
                show,
            );
        } else {
            show(Ok(json!({})));
        }
    }

    pub(super) fn activity(&mut self) {
        self.details(None)
    }

    pub(super) fn details(&self, id: Option<&str>) {
        let chat = self
            .private
            .as_ref()
            .map_or(&self.chat, |p| &p.session.chat);
        let english = crate::appearance::current().english;
        let body = panel(tr("Aktivitäten und Änderungen"));
        for item in chat
            .messages
            .iter()
            .filter(|m| id.is_none_or(|key| key == m.id))
        {
            if item.role == "tool" && !item.content.is_empty() {
                zentrale_transcript::dom::tool_section(
                    &body,
                    item.tool_name.as_deref().unwrap_or_default(),
                    &item
                        .tool_command
                        .as_ref()
                        .map(|cmd| json!({"arguments":{"command":cmd}}))
                        .unwrap_or_default(),
                    &item.content,
                    id.is_some(),
                    english,
                );
            }
            for entry in &item.activities {
                activity(&body, entry, id.is_some(), english);
            }
            for change in item
                .changes
                .iter()
                .chain(item.change.iter().filter(|_| item.changes.is_empty()))
            {
                let title = format!(
                    "{}   +{}  −{}",
                    text(change, "path"),
                    change["added"],
                    change["removed"]
                );
                review::diff::show(&section(&body, &title, true), change, None);
            }
        }
        if body.child_element_count() == 0 {
            append(
                &body,
                "p",
                tr("Im geladenen Verlauf gibt es noch keine Aktivitäten."),
            );
        }
    }

    pub(super) fn usage(&mut self) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        load("usageSummary", json!({"id":agent.id}), usage_panel);
    }
}

fn usage_panel(data: Value) {
    let body = panel(tr("Verbrauch und Diagnose"));
    let totals = &data["usageSummary"];
    let number = |key: &str| totals[key].as_f64().unwrap_or(0.);
    let requests = number("requestCount");
    let tokens = |key: &str, unknown: &str| {
        if number(unknown) == requests && number(key) == 0. {
            tr("Nicht gemeldet").to_owned()
        } else {
            format!("{} Tokens", number(key))
        }
    };
    let cost = |key: &str| {
        if requests == number("unknownPrices") {
            return tr("Nicht gemeldet").to_owned();
        }
        format!(
            "{}{:.4} USD",
            if totals["estimated"] == true {
                "≈ "
            } else {
                ""
            },
            number(key)
        )
    };
    let metrics = append(&body, "dl", "");
    for (name, value) in [
        (tr("Anfragen"), requests.to_string()),
        (tr("Eingabe"), tokens("inputTokens", "unknownTokenCounts")),
        (tr("Ausgabe"), tokens("outputTokens", "unknownTokenCounts")),
        (tr("Kosten"), cost("realCost")),
        (tr("Vergleichskosten"), cost("fictionalCost")),
        (
            tr("Cache gelesen"),
            if number("cacheInputTokens") > 0. {
                format!(
                    "{:.0} %",
                    100. * number("cacheReadTokens") / number("cacheInputTokens")
                )
            } else {
                tr("Nicht gemeldet").into()
            },
        ),
        (
            tr("Cache geschrieben"),
            tokens("cacheWriteTokens", "unknownCacheWrites"),
        ),
    ] {
        append(&metrics, "dt", name);
        append(&metrics, "dd", &value);
    }
    for (key, label) in [
        ("unknownPrices", tr("vollständige Preise")),
        ("unknownTokenCounts", tr("genaue Tokenzahlen")),
        ("unknownCacheWrites", tr("Cache-Schreibdaten")),
    ] {
        let missing = number(key);
        if missing > 0. && missing < requests {
            let note = if missing == 1. {
                fill(tr("Bei einer Anfrage fehlen {}."), &[&label])
            } else {
                fill(tr("Bei {} Anfragen fehlen {}."), &[&missing, &label])
            };
            append(&body, "p", &note);
        }
    }
    append(&body, "h2", tr("Letzte Modellrunden"));
    if rows(&data, "inferenceTraces").is_empty() {
        append(&body, "p", tr("Noch keine Diagnose verfügbar."));
        return;
    }
    append(
        &body,
        "p",
        tr(
            "Gezählt werden abgeschlossene Modellanfragen. Auch abgebrochene und fehlgeschlagene Versuche können Kosten verursachen.",
        ),
    );
    for r in rows(&data, "inferenceTraces") {
        let group = section(
            &body,
            &format!(
                "{} · {} · {} ms · {}",
                text(r, "modelId"),
                text(r, "purpose"),
                r["durationMillis"],
                if r["outcome"] == "completed" {
                    tr("Erfolgreich")
                } else {
                    text(r, "outcome")
                }
            ),
            false,
        );
        append(
            &group,
            "p",
            format!(
                "{} · {} · {}",
                text(r, "createdAt"),
                fill(tr("Versuche insgesamt · {}"), &[&r["attemptCount"]]),
                text(r, "reasoningLevel")
            )
            .trim_end_matches(" · "),
        );
        if r["tokensKnown"] == true {
            append(
                &group,
                "p",
                &fill(
                    tr("{} Tokens eingehend · {} ausgehend"),
                    &[&r["inputTokens"], &r["outputTokens"]],
                ),
            );
        }
        if r["cacheReadKnown"] == true {
            append(
                &group,
                "p",
                &fill(tr("{} Tokens aus dem Cache"), &[&r["cachedTokens"]]),
            );
        }
        if r["estimatedSystemTokens"].is_number() {
            append(
                &group,
                "p",
                &fill(
                    tr("Kontext · System {} · Werkzeuge {} · Verlauf {} · Laufzeit {}"),
                    &[
                        &r["estimatedSystemTokens"],
                        &r["estimatedToolTokens"],
                        &r["estimatedConversationTokens"],
                        &r["estimatedRuntimeTokens"],
                    ],
                ),
            );
            append(
                &group,
                "p",
                &fill(
                    tr("{} von {} Nachrichten unverändert · {}"),
                    &[
                        &r["sharedMessages"],
                        &r["messageCount"],
                        &text(r, "prefixChange"),
                    ],
                ),
            );
        }
        for a in rows(r, "attempts") {
            append(
                &group,
                "pre",
                &format!(
                    "#{}  {}  {} ms  {} Bytes  {}{}",
                    a["number"],
                    text(a, "transport"),
                    a["durationMillis"],
                    a["sentBytes"],
                    text(a, "outcome"),
                    if a["tokensKnown"] == true {
                        ""
                    } else {
                        tr(" · Tokenzahl unbekannt")
                    }
                ),
            );
        }
    }
}
