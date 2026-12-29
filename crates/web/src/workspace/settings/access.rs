use super::*;
use gpui_kit::component::button::Button;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::workspace) enum Section {
    Machines,
    Pools,
    Keys,
    Hosts,
}

pub(super) const SECTIONS: [Section; 4] = [
    Section::Machines,
    Section::Pools,
    Section::Keys,
    Section::Hosts,
];

impl Section {
    pub(super) fn slug(self) -> &'static str {
        match self {
            Self::Machines => "hosts",
            Self::Pools => "pools",
            Self::Keys => "ssh-keys",
            Self::Hosts => "trusted-hosts",
        }
    }

    pub(super) fn label(self) -> &'static str {
        tr(match self {
            Self::Machines => "Maschinen",
            Self::Pools => "Pools",
            Self::Keys => "SSH-Schlüssel",
            Self::Hosts => "Vertrauenswürdige Hosts",
        })
    }

    fn add(self) -> &'static str {
        tr(match self {
            Self::Machines => "Maschine hinzufügen",
            Self::Pools => "Pool hinzufügen",
            Self::Keys => "SSH-Schlüssel erzeugen",
            Self::Hosts => "Host-Schlüssel hinzufügen",
        })
    }

    fn glyph(self) -> Glyph {
        match self {
            Self::Machines => Glyph::Server,
            Self::Pools => Glyph::Layers,
            Self::Keys => Glyph::Key,
            Self::Hosts => Glyph::ShieldAlert,
        }
    }
}

pub(in crate::workspace) struct Page {
    personal: bool,
    data: Option<Rc<Value>>,
    error: Option<String>,
}

pub(super) fn tabs(
    route: SettingsRoute,
    active: usize,
    compact: bool,
    cx: &mut Context<Workspace>,
) -> gpui_kit::Div {
    setting_tabs(SECTIONS.into_iter().enumerate().map(|(index, section)| {
        let label = if compact && section == Section::Hosts {
            tr("Host-Schlüssel")
        } else {
            section.label()
        };
        setting_tab(
            index,
            label,
            (!compact).then_some(section.glyph()),
            active == index,
            cx,
            move |_| route.select(Area::Machines, index).navigate(),
        )
    }))
}

impl Workspace {
    pub(in crate::workspace) fn open_access(&mut self, personal: bool) {
        self.settings_access = Some(Page {
            personal,
            data: None,
            error: None,
        });
        self.refresh_access();
    }

    pub(in crate::workspace) fn refresh_access(&mut self) {
        let Some(page) = &self.settings_access else {
            return;
        };
        let Some(notify) = self.web.notify.clone() else {
            return;
        };
        let personal = page.personal;
        self.access_request = self.access_request.wrapping_add(1);
        let request = self.access_request;
        wasm_bindgen_futures::spawn_local(async move {
            let result = crate::browser::post("machines", json!({"personal":personal})).await;
            notify(Event::AccessLoaded(request, result));
        });
    }

    pub(in crate::workspace) fn load_access(
        &mut self,
        request: u64,
        result: Result<Value, String>,
    ) {
        if request == self.access_request
            && let Some(page) = &mut self.settings_access
        {
            match result {
                Ok(data) => {
                    page.data = Some(Rc::new(data));
                    page.error = None;
                }
                Err(error) => page.error = Some(error),
            }
        }
    }

    pub(super) fn access_settings(
        &self,
        section: Section,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let page = self.settings_access.as_ref().unwrap();
        let personal = page.personal;
        let owner = if personal {
            text(&self.account, "id")
        } else {
            ""
        }
        .to_owned();
        let mut content = div().w_full().flex().flex_col().gap_2();
        if let Some(error) = &page.error {
            content = content
                .child(Alert::error("access-error", error.clone()).banner())
                .child(button(
                    tr("Erneut versuchen"),
                    false,
                    cx,
                    Self::refresh_access,
                ));
        }
        if let Some(data) = &page.data {
            let (action_data, action_owner) = (data.clone(), owner.clone());
            content = content.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        button(tr("+ Hinzufügen"), true, cx, move |_| {
                            forms::settings(|| match section {
                                Section::Machines => machines::editor::machine(
                                    &action_data,
                                    &action_owner,
                                    json!({}),
                                ),
                                Section::Pools => {
                                    machines::pool(&action_data, &action_owner, &Value::Null)
                                }
                                Section::Keys => keys::generate(personal, false),
                                Section::Hosts => keys::edit("trust", personal, &Value::Null),
                            })
                        })
                        .small()
                        .h(px(crate::appearance::CONTROL_HEIGHT))
                        .accessibility_label(section.add())
                        .tooltip(section.add()),
                    )
                    .when(section == Section::Keys, |bar| {
                        bar.child(button(
                            tr("ECDSA für ältere Server"),
                            false,
                            cx,
                            move |_| forms::settings(|| keys::generate(personal, true)),
                        ))
                    }),
            );
            let rows = match section {
                Section::Machines => rows(data, "machines").to_vec(),
                Section::Pools => rows(data, "pools").to_vec(),
                Section::Keys | Section::Hosts => keys::describe(data, section == Section::Hosts),
            };
            if rows.is_empty() {
                content = content.child(
                    div()
                        .text_sm()
                        .text_color(color(MUTED))
                        .child(tr("Noch keine Einträge.")),
                );
            }
            for entry in rows {
                content = content.child(if matches!(section, Section::Machines | Section::Pools) {
                    machine_row(section, data, &owner, entry)
                } else {
                    key_row(entry, personal)
                });
            }
        } else if page.error.is_none() {
            content = content.child(
                div()
                    .text_sm()
                    .text_color(color(MUTED))
                    .child(tr("Wird geladen …")),
            );
        }
        content
    }
}

fn row(title: &str, detail: String, actions: gpui_kit::Div) -> gpui_kit::Div {
    settings_list_row()
        .child(
            settings_row_description()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title.to_owned()),
                )
                .when(!detail.is_empty(), |d| {
                    d.child(div().text_xs().text_color(color(MUTED)).child(detail))
                }),
        )
        .child(actions)
}

fn row_button(id: String, label: &'static str, glyph: Glyph) -> Button {
    kit_button(id)
        .ghost()
        .compact()
        .size(px(crate::appearance::CONTROL_HEIGHT))
        .p_0()
        .icon(icon(glyph, 16., INK))
        .tooltip(label)
        .accessibility_label(label)
}

fn icon_command(id: String, label: &'static str, glyph: Glyph, run: impl Fn() + 'static) -> Button {
    row_button(id, label, glyph).on_click(move |_, _, _| forms::settings(&run))
}

fn machine_row(section: Section, data: &Rc<Value>, owner: &str, item: Value) -> gpui_kit::Div {
    let pool = section == Section::Pools;
    let id = text(&item, "id");
    let mut details = if pool {
        rows(&item, "memberIds")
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
            text(&item, "user"),
            text(&item, "host")
        )]
    };
    if item["jumpHostOnly"] == true {
        details.push(tr("Jump-Host").into());
    }
    if let Some(key) = rows(data, "sshKeys")
        .iter()
        .find(|key| key["id"] == item["keyId"])
        && !text(key, "name").is_empty()
    {
        details.push(text(key, "name").into());
    }
    if rows(&item, "properties").iter().any(|property| {
        property
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("gpu"))
    }) {
        details.push("GPU".into());
    }
    let (edit, data, actor) = (item.clone(), data.clone(), owner.to_owned());
    let (target, scope) = (id.to_owned(), owner.to_owned());
    let remove = item.clone();
    row(
        text(&item, "name"),
        details.join(", "),
        settings_row_actions()
            .child(icon_command(
                format!("edit-{id}"),
                tr("Bearbeiten"),
                Glyph::Pencil,
                move || {
                    if pool {
                        machines::pool(&data, &actor, &edit)
                    } else {
                        machines::editor::machine(&data, &actor, edit.clone())
                    }
                },
            ))
            .child(icon_command(
                format!("test-{id}"),
                tr("Verbindung testen"),
                Glyph::Activity,
                move || {
                    if pool {
                        machines::probe_pool(&target, scope.clone())
                    } else {
                        machines::probe(&target, scope.clone())
                    }
                },
            ))
            .child(icon_command(
                format!("remove-{id}"),
                tr("Löschen"),
                Glyph::Trash,
                move || machines::remove(if pool { "pool" } else { "machine" }, &remove),
            )),
    )
}

fn key_row(key: Value, personal: bool) -> gpui_kit::Div {
    let id = key["id"].to_string();
    let mut detail: Vec<_> = rows(&key, "badges")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    detail.extend(
        [text(&key, "usage"), text(&key, "fingerprint")]
            .into_iter()
            .filter(|s| !s.is_empty()),
    );
    let public = text(&key, "publicKey").to_owned();
    let details = key.clone();
    let copy = row_button(format!("copy-key-{id}"), tr("Kopieren"), Glyph::Copy).on_click(
        move |_, _, cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(public.clone())),
    );
    row(
        text(&key, "name"),
        detail.join(", "),
        settings_row_actions().child(copy).child(icon_command(
            format!("details-key-{id}"),
            tr("Details"),
            Glyph::Eye,
            move || keys::public(&details, personal).save(),
        )),
    )
}
