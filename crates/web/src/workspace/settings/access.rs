use super::*;
use gpui_kit::component::{button::Button, tab::TabBar, toolbar::Toolbar};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::workspace) enum Section {
    Machines,
    Pools,
    Keys,
    Hosts,
}

const SECTIONS: [Section; 4] = [
    Section::Machines,
    Section::Pools,
    Section::Keys,
    Section::Hosts,
];

impl Section {
    fn label(self) -> &'static str {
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
}

pub(in crate::workspace) struct Page {
    section: Section,
    personal: bool,
    data: Option<Rc<Value>>,
    error: Option<String>,
}

impl Workspace {
    pub(in crate::workspace) fn open_access(&mut self, section: Section, personal: bool) {
        self.settings_access = Some(Page {
            section,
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

    pub(super) fn access_settings(&self, width: f32, cx: &mut Context<Self>) -> gpui_kit::Div {
        let page = self.settings_access.as_ref().unwrap();
        let admin = self.account["role"] == "admin";
        let compact = width < 670.;
        let section = page.section;
        let personal = page.personal;
        let owner = if personal {
            text(&self.account, "id")
        } else {
            ""
        }
        .to_owned();
        let back = control("access-back", cx, |workspace| {
            workspace.settings_access = None
        })
        .ghost()
        .icon(Glyph::ArrowLeft)
        .accessibility_label(tr("Zurück zu Einstellungen"))
        .tooltip(tr("Zurück zu Einstellungen"));
        let tabs = SECTIONS
            .iter()
            .fold(
                TabBar::new("access-tabs")
                    .underline()
                    .selected_index(section as usize),
                |bar, tab| {
                    bar.child(if compact && *tab == Section::Hosts {
                        tr("Host-Schlüssel")
                    } else {
                        tab.label()
                    })
                },
            )
            .on_click(cx.listener(|workspace, index: &usize, _, cx| {
                if let Some(page) = &mut workspace.settings_access {
                    page.section = SECTIONS[*index];
                    cx.notify();
                }
            }));
        let scope_switch = TabBar::new("access-scope")
            .underline()
            .child(tr("Persönlich"))
            .child(tr("Global"))
            .selected_index(usize::from(!personal))
            .on_click(cx.listener(move |workspace, index: &usize, _, cx| {
                if (*index == 0) != personal {
                    workspace.open_access(section, *index == 0);
                    cx.notify();
                }
            }));
        let heading = Toolbar::new("access-heading")
            .min_h(px(58.))
            .px_4()
            .border_b_1()
            .border_color(color(LINE))
            .child(back)
            .content(Label::new(tr("Maschinen und SSH-Schlüssel")).text_lg());
        let mut content = div()
            .w_full()
            .max_w(px(1040.))
            .mx_auto()
            .p(px(if compact { 16. } else { 28. }))
            .flex()
            .flex_col()
            .gap_3()
            .when(admin, |view| view.child(scope_switch))
            .child(div().id("access-tab-strip").overflow_x_scroll().child(tabs));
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
                    .child(button(section.add(), true, cx, move |_| match section {
                        Section::Machines => {
                            machines::editor::machine(&action_data, &action_owner, json!({}))
                        }
                        Section::Pools => machines::pool(&action_data, &action_owner, &Value::Null),
                        Section::Keys => keys::generate(personal, false),
                        Section::Hosts => keys::edit("trust", personal, &Value::Null),
                    }))
                    .when(section == Section::Keys, |bar| {
                        bar.child(button(
                            tr("ECDSA für ältere Server"),
                            false,
                            cx,
                            move |_| keys::generate(personal, true),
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
                        .p_4()
                        .text_color(color(MUTED))
                        .child(tr("Noch keine Einträge.")),
                );
            }
            for entry in rows {
                content = content.child(if matches!(section, Section::Machines | Section::Pools) {
                    machine_row(section, data, &owner, entry, compact)
                } else {
                    key_row(entry, personal, compact)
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
        div().flex().flex_col().size_full().child(heading).child(
            div()
                .id("access-content")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(content),
        )
    }
}

fn row(title: &str, detail: String, compact: bool, actions: gpui_kit::Div) -> gpui_kit::Div {
    div()
        .flex()
        .when(compact, |row| row.flex_col().items_start())
        .when(!compact, |row| row.items_center())
        .gap_3()
        .p_3()
        .rounded(px(9.))
        .border_1()
        .border_color(color(LINE))
        .bg(color(SURFACE))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(Label::new(title.to_owned()))
                .when(!detail.is_empty(), |d| {
                    d.child(div().text_sm().text_color(color(MUTED)).child(detail))
                }),
        )
        .child(actions.flex().flex_wrap().gap_1())
}

fn command(id: String, label: &'static str, run: impl Fn() + 'static) -> Button {
    Button::new(id)
        .ghost()
        .compact()
        .label(label)
        .on_click(move |_, _, _| run())
}

fn machine_row(
    section: Section,
    data: &Rc<Value>,
    owner: &str,
    item: Value,
    compact: bool,
) -> gpui_kit::Div {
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
        compact,
        div()
            .child(command(format!("edit-{id}"), tr("Bearbeiten"), move || {
                if pool {
                    machines::pool(&data, &actor, &edit)
                } else {
                    machines::editor::machine(&data, &actor, edit.clone())
                }
            }))
            .child(command(
                format!("test-{id}"),
                tr("Verbindung testen"),
                move || {
                    if pool {
                        machines::probe_pool(&target, scope.clone())
                    } else {
                        machines::probe(&target, scope.clone())
                    }
                },
            ))
            .child(command(format!("remove-{id}"), tr("Löschen"), move || {
                machines::remove(if pool { "pool" } else { "machine" }, &remove)
            })),
    )
}

fn key_row(key: Value, personal: bool, compact: bool) -> gpui_kit::Div {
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
    let copy = Button::new(format!("copy-key-{id}"))
        .ghost()
        .compact()
        .label(tr("Kopieren"))
        .on_click(move |_, _, cx| {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(public.clone()))
        });
    row(
        text(&key, "name"),
        detail.join(", "),
        compact,
        div().child(copy).child(command(
            format!("details-key-{id}"),
            tr("Details"),
            move || keys::public(&details, personal).save(),
        )),
    )
}
