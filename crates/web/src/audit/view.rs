use super::reviews;
use serde_json::Value;
use wasm_bindgen::prelude::*;
use web_sys::{Element, js_sys::Date};
use zentrale_transcript::{
    activity::View,
    dom::{append, render, rows, section, text},
};

pub(crate) const QUERY: &str = "query($id:String!){
 approvals(agentId:$id,limit:500){id tool arguments callId allowed reason blanket createdAt}
 goalReviews(agentId:$id,limit:500){id approverId status reason evidence nextStep blocker}
}";

#[wasm_bindgen]
pub fn audit_query() -> String {
    QUERY.into()
}

#[wasm_bindgen]
pub fn audit_view(
    root: Element,
    input: &str,
    english: bool,
    diagnostics: bool,
) -> Result<(), JsValue> {
    let data: Value = serde_json::from_str(input).map_err(|_| "invalid transcript")?;
    show(
        &root,
        &data,
        View {
            english,
            diagnostics,
        },
        true,
    );
    Ok(())
}

pub(crate) fn show(root: &Element, data: &Value, view: View, portals: bool) {
    let tr = |de, en| if view.english { en } else { de };
    let messages = rows(data, "messages");
    let approvals = rows(data, "approvals");
    let list = reviews(messages, approvals, Date::parse);
    root.set_text_content(None);
    let body = append(root, "div", "");
    body.set_class_name("audit-log");
    if let Some(error) = data["error"].as_str() {
        let _ = append(&body, "p", error).set_attribute("role", "alert");
    }
    if list.is_empty() {
        append(
            &body,
            "p",
            tr("Noch keine Aktionen geprüft.", "No actions reviewed yet."),
        );
        return;
    }
    append(
        &body,
        "p",
        &format!(
            "{} {}",
            list.len(),
            tr(
                "Prüfungen im angezeigten Verlauf",
                "reviews in the displayed history"
            )
        ),
    );
    let ol = append(&body, "ol", "");
    ol.set_attribute("aria-label", tr("Freigabeprüfungen", "Approval reviews"))
        .unwrap();
    let len = list.len();
    for (i, r) in list.into_iter().enumerate() {
        let m = &messages[r.request];
        let li = append(&ol, "li", "");
        let header = append(&li, "header", "");
        let tool = text(&r.context, "action");
        let title = if tool.is_empty() {
            tr(
                "Anfrage aus älterem Verlauf",
                "Request from earlier history",
            )
            .into()
        } else {
            view.tool_label(tool, &r.context["arguments"])
        };
        append(&header, "h3", &title);
        let pending = data["working"] == true && i + 1 == len && r.decision.is_null();
        let state = |label: &str, kind: &str| append(&header, "strong", label).set_class_name(kind);
        if tool == "goal_completion" {
            let record = rows(data, "goalReviews")
                .iter()
                .find(|a| a["id"] == m["id"] && a["approverId"] == data["reviewer"]);
            let status = record.map_or("", |a| text(a, "status"));
            state(
                match status {
                    "complete" => tr("Ziel erreicht", "Goal achieved"),
                    "continue" => tr("Weitere Arbeit nötig", "More work required"),
                    "blocked" => tr("Blockiert", "Blocked"),
                    "paused" => tr("Pausiert", "Paused"),
                    "superseded" => tr(
                        "Durch neue Anweisung überholt",
                        "Superseded by new instructions",
                    ),
                    "" if pending => tr("Wird geprüft", "Under review"),
                    "" => tr(
                        "Keine Abschlussprüfung erfasst",
                        "No completion review recorded",
                    ),
                    s => s,
                },
                if status == "complete" { "positive" } else { "" },
            );
            append(&li, "p", text(&r.context["goal"], "objective"));
            if let Some(record) = record {
                for key in ["reason", "evidence", "nextStep", "blocker"] {
                    let value = text(record, key);
                    if !value.is_empty() {
                        if key == "evidence" {
                            append(&li, "small", tr("Geprüfte Belege", "Verified evidence"));
                        }
                        append(&li, "p", value);
                    }
                }
            }
        } else {
            let receipt = r.receipt.map(|index| &approvals[index]);
            let finished = messages.get(r.steps.end).filter(|_| !r.decision.is_null());
            let stamp = text(receipt.or(finished).unwrap_or(m), "createdAt");
            if Date::parse(stamp).is_finite() {
                let date = Date::new(&stamp.into());
                let clock = format!("{:02}:{:02}", date.get_hours(), date.get_minutes());
                let node = append(&header, "time", &clock);
                let _ = node.set_attribute("datetime", stamp);
                let _ = node.set_attribute("title", stamp);
            }
            match receipt {
                Some(a) if a["allowed"] == true => state(tr("Genehmigt", "Approved"), "positive"),
                Some(_) => state(tr("Abgelehnt", "Denied"), "negative"),
                None if pending => state(tr("Wird geprüft", "Under review"), ""),
                None => state(tr("Keine Freigabe erfasst", "No approval recorded"), ""),
            }
            let parts = view.entry(tool, &r.context, "");
            // Derive the collapsed caption from the already filtered request.
            // Never project a provider's raw input or a Humanizer passage.
            if let Some(line) = parts.iter().find_map(|part| match part {
                zentrale_transcript::activity::Part::Code { text, .. } => text.lines().next(),
                zentrale_transcript::activity::Part::Path(path) => Some(path.as_str()),
                _ => None,
            }) {
                append(&li, "code", line);
            }
            let reason = text(receipt.unwrap_or(&r.decision), "reason");
            if !reason.is_empty() {
                append(&li, "p", reason);
            }
            if receipt.is_some_and(|a| a["blanket"] == true && a["allowed"] == true) {
                append(
                    &li,
                    "small",
                    tr("Wiederholtes Lesen erlaubt", "Repeated reads allowed"),
                );
            }
            if !tool.is_empty() {
                let detail = section(&li, tr("Anfrage ansehen", "View request"), false);
                render(&detail, parts);
            }
        }
        if !r.steps.is_empty() {
            let steps = &messages[r.steps.clone()];
            let title = tr("Prüfschritte", "Inspection steps");
            let tools = steps.iter().filter(|s| s["role"] == "tool").count();
            let caption = if tools == 0 {
                title.to_owned()
            } else {
                format!("{title} · {tools}")
            };
            let detail = section(&li, &caption, false);
            if portals {
                let target = append(&detail, "div", "");
                let _ = target
                    .set_attribute("data-steps", &format!("{} {}", r.steps.start, r.steps.end));
                let _ =
                    target.set_attribute("data-working", if pending { "true" } else { "false" });
            } else {
                for step in steps {
                    let content = text(step, "content");
                    match text(step, "role") {
                        "tool" => zentrale_transcript::dom::tool_section(
                            &detail,
                            text(step, "toolName"),
                            step,
                            content,
                            false,
                            view.english,
                        ),
                        "assistant" | "user" => {
                            append(&detail, "p", content);
                        }
                        _ => {}
                    }
                    for entry in rows(step, "activities") {
                        zentrale_transcript::dom::activity(&detail, entry, false, view.english);
                    }
                    for change in rows(step, "changes") {
                        zentrale_transcript::dom::diff(&detail, change);
                    }
                }
            }
        }
    }
}
