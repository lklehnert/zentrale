use super::*;
use gpui_kit::component::button::Button;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::workspace) enum Section {
    Machines,
    Pools,
}
pub(super) const SECTIONS: [Section; 2] = [Section::Machines, Section::Pools];

impl Section {
    pub(super) fn slug(self) -> &'static str {
        match self {
            Self::Machines => "hosts",
            Self::Pools => "pools",
        }
    }

    pub(super) fn label(self) -> &'static str {
        tr(match self {
            Self::Machines => "Maschinen",
            Self::Pools => "Pools",
        })
    }

    fn action(self) -> &'static str {
        tr(match self {
            Self::Machines => "Maschinen-YAML bearbeiten",
            Self::Pools => "Pool-YAML hinzufügen",
        })
    }

    pub(super) fn glyph(self) -> Glyph {
        match self {
            Self::Machines => Glyph::Server,
            Self::Pools => Glyph::Layers,
        }
    }
}

pub(in crate::workspace) struct Page {
    personal: bool,
    data: Option<Rc<Value>>,
    error: Option<String>,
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
            let action_data = data.clone();
            content = content.child(
                div().flex().flex_wrap().gap_2().child(
                    button(section.action(), true, cx, move |_| {
                        forms::settings(|| match section {
                            Section::Machines => machines::editor::machines(personal),
                            Section::Pools => machines::editor::pool(&action_data, personal, ""),
                        })
                    })
                    .small()
                    .h(px(crate::appearance::CONTROL_HEIGHT)),
                ),
            );
            let rows = rows(
                data,
                match section {
                    Section::Machines => "machines",
                    Section::Pools => "pools",
                },
            );
            if rows.is_empty() {
                content = content.child(
                    div()
                        .text_sm()
                        .text_color(color(MUTED))
                        .child(tr("Noch keine Einträge.")),
                );
            }
            for entry in rows {
                content = content.child(machine_row(section, data, personal, entry));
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
    let mut actions = settings_row_actions();
    if pool {
        let data = data.clone();
        let edit = id.to_owned();
        actions = actions.child(icon_command(
            format!("edit-{id}"),
            tr("Pool-YAML bearbeiten"),
            Glyph::Pencil,
            move || machines::editor::pool(&data, personal, &edit),
        ));
    }
    let target = id.to_owned();
    actions = actions.child(icon_command(
        format!("test-{id}"),
        tr("Verbindung testen"),
        Glyph::Activity,
        move || {
            if pool {
                machines::probe_pool(&target)
            } else {
                machines::probe(&target)
            }
        },
    ));
    if pool {
        let remove = item.clone();
        actions = actions.child(icon_command(
            format!("remove-{id}"),
            tr("Löschen"),
            Glyph::Trash,
            move || machines::remove_pool(&remove),
        ));
    }
    row(text(item, "name"), details.join(", "), actions)
}
