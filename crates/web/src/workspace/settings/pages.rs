use super::*;
use Area::*;
use gpui_kit::component::button::Button;

#[derive(Default)]
pub(in crate::workspace) struct Preferences {
    request: u64,
    data: HashMap<&'static str, Result<Rc<Value>, String>>,
    pub(super) period: report::Period,
    pub(super) chart: usage::Chart,
}

impl Preferences {
    pub(in crate::workspace) fn clear(&mut self) {
        self.request = self.request.wrapping_add(1);
        self.data.clear();
        self.chart.clear();
    }

    pub(in crate::workspace) fn receive(
        &mut self,
        request: u64,
        key: &'static str,
        result: Result<Value, String>,
    ) {
        if request == self.request {
            if key == "usageReport"
                && let Ok(data) = &result
            {
                self.chart.update(rows(data, key));
            }
            self.data.insert(key, result.map(Rc::new));
        }
    }

    // One slow or unavailable service must not block other sections.
    pub(super) fn block(
        &self,
        key: &'static str,
        cx: &mut Context<Workspace>,
        render: impl FnOnce(&Rc<Value>, &mut Context<Workspace>) -> gpui_kit::Div,
    ) -> gpui_kit::Div {
        match self.data.get(key) {
            Some(Ok(value)) => render(value, cx),
            Some(Err(message)) => stack()
                .gap_2()
                .child(Alert::error(format!("{key}-error"), message.clone()).banner())
                .child(
                    div().flex().child(
                        control(format!("{key}-retry"), cx, Workspace::refresh_settings)
                            .outline()
                            .label(tr("Erneut versuchen")),
                    ),
                ),
            None => note(tr("Wird geladen …")),
        }
    }
}

impl Workspace {
    fn request_settings(&self, key: &'static str, query: &'static str, args: Value) {
        let Some(notify) = self.web.notify.clone() else {
            return;
        };
        let request = self.preferences.request;
        wasm_bindgen_futures::spawn_local(async move {
            let result = crate::browser::post(query, args).await.map(|mut data| {
                if query == MEMORY {
                    data["shortChatMemory"] = data[MEMORY].take();
                }
                data
            });
            notify(Event::SettingsLoaded(request, key, result));
        });
    }

    pub(super) fn refresh_settings(&mut self) {
        let Some(route) = self.settings_route else {
            return;
        };
        self.preferences.clear();
        let get = |key| self.request_settings(key, key, json!({}));
        let scoped = |key| self.request_settings(key, key, json!({"personal":!route.global}));
        match route.selected() {
            General => get("shortChatMemory"),
            Models => {
                scoped("modelPresetPolicy");
                get(if route.global {
                    "modelServer"
                } else {
                    "personalProviders"
                });
            }
            Work => {
                scoped("machines");
                get(if route.global {
                    "vmPythonSettings"
                } else {
                    "agentWorkspaces"
                });
            }
            Usage => {
                let (from, to) = self.preferences.period.range();
                self.preferences.chart.days = report::range_days(&from, &to);
                self.request_settings(
                    "usageReport",
                    if route.global {
                        "usageReport"
                    } else {
                        "myUsageReport"
                    },
                    json!({"from":from,"to":to}),
                );
            }
            Git | Connections => {
                self.request_settings(
                    "gitConnections",
                    "gitConnections",
                    json!({"global":route.global}),
                );
                if route.global {
                    get("domainShares");
                    get("vpnSettings");
                } else {
                    get(forms::account::IDENTITY);
                }
            }
            Rules => {
                for key in [
                    "shortChatSettings",
                    "privateChatSettings",
                    "webSettings",
                    "humanizerSettings",
                ] {
                    get(key)
                }
            }
            Accounts => {}
        }
    }

    pub(super) fn settings_page(
        &self,
        route: SettingsRoute,
        available: f32,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        match route.selected() {
            General => self.general(route, cx),
            Models => self.preferences.models(route, available < 460., cx),
            Work => self.preferences.work(route, cx),
            Git | Connections => self.preferences.connections(route, cx),
            Rules => self.preferences.rules(route, cx),
            Usage => self.preferences.usage(route, available < 660., cx),
            Accounts => unreachable!(),
        }
    }

    fn general(&self, route: SettingsRoute, cx: &mut Context<Self>) -> gpui_kit::Div {
        use crate::appearance::ThemePreference;
        let display = crate::appearance::current();
        let owner = cx.weak_entity();
        let device = panel()
            .child(row(tr("Design"), "").child(segment(
                "settings-theme",
                ThemePreference::ALL.map(|theme| theme.label()),
                Some([Glyph::Monitor, Glyph::Sun, Glyph::Moon]),
                display.preference as usize,
                cx,
                |_, i, cx| {
                    let mut display = crate::appearance::current();
                    display.preference = ThemePreference::ALL[i];
                    display.save();
                    apply_theme(cx);
                },
            )))
            .child(divider())
            .child(row(tr("Sprache"), "").child(segment(
                "settings-language",
                ["Deutsch", "English"],
                None,
                usize::from(display.english),
                cx,
                |_, i, cx| {
                    let mut display = crate::appearance::current();
                    display.english = i == 1;
                    display.save();
                    apply_theme(cx);
                },
            )))
            .child(divider())
            .child(
                row(
                    tr("Werkzeugdetails anzeigen"),
                    tr("Technische Angaben zu Aufrufen im Verlauf einblenden."),
                )
                .child(
                    Switch::new("settings-diagnostics")
                        .cursor_pointer()
                        .checked(display.diagnostics)
                        .accessibility_label(tr("Werkzeugdetails anzeigen"))
                        .on_change(move |enabled, _, cx| {
                            let mut display = crate::appearance::current();
                            display.diagnostics = *enabled;
                            display.save();
                            let _ = owner.update(cx, |_, cx| cx.notify());
                        }),
                ),
            );
        let memory = self.preferences.block("shortChatMemory", cx, |data, cx| {
            memory_settings(route, data, cx)
        });
        page()
            .child(group(section(tr("Auf diesem Gerät")), device))
            .child(group(section(tr("Erinnerungen")), memory))
    }
}

fn memory_settings(
    route: SettingsRoute,
    data: &Value,
    cx: &mut Context<Workspace>,
) -> gpui_kit::Div {
    let value = &data["shortChatMemory"];
    let enabled = value["enabled"] == true;
    let entries = rows(value, "entries");
    let pending = entries.iter().filter(|e| e["pending"] == true).count();
    let revision = value["revision"].clone();
    let owner = cx.weak_entity();
    let switch = Switch::new("memory-enabled")
        .cursor_pointer()
        .checked(enabled)
        .accessibility_label(tr("Erinnerungen verwenden"))
        .on_change(move |enable, _, cx| {
            let _ = owner.update(cx, |w, cx| {
                w.preferences.data.remove("shortChatMemory");
                let action = if *enable { "enable" } else { "disable" };
                w.request_settings(
                    "shortChatMemory",
                    MEMORY,
                    json!({"action":action,"revision":revision}),
                );
                cx.notify();
            });
        });
    let saved = entries.len() - pending;
    let (detail, action) = if entries.is_empty()
        && let Some(rev) = value["revision"].as_u64()
    {
        (
            tr("Noch keine Erinnerungen.").to_owned(),
            launch("create-memory", tr("Hinzufügen"), move || {
                memory_form(rev, &Value::Null, false).save()
            })
            .icon(Glyph::Plus),
        )
    } else if pending > 0 {
        (
            format!("{saved} {} · {pending} {}", tr("gespeichert"), tr("offen")),
            link(route, Detail::Memory, tr("Vorschläge prüfen")),
        )
    } else {
        (
            format!("{saved} {}", tr("gespeichert")),
            link(route, Detail::Memory, tr("Verwalten")),
        )
    };
    panel()
        .child(
            row(
                tr("Erinnerungen verwenden"),
                tr("Nur reguläre Chats senden bestätigte Erinnerungen ans Modell."),
            )
            .child(switch),
        )
        .child(divider())
        .child(row(tr("Gespeicherte Erinnerungen"), detail).child(action))
}

impl Preferences {
    fn connections(&self, route: SettingsRoute, cx: &mut Context<Workspace>) -> gpui_kit::Div {
        let mut content = page();
        if !route.global {
            content = content.child(group(
                section(tr("Identität für Commits")),
                panel().child(self.block("commitIdentity", cx, |data, _| {
                    let saved = &data["commitIdentity"];
                    let name = text(saved, "name");
                    decorated_row(
                        Some(Glyph::User),
                        if name.is_empty() {
                            tr("Nicht festgelegt")
                        } else {
                            name
                        },
                        text(saved, "email"),
                    )
                    .child(link(route, Detail::Identity, tr("Bearbeiten")))
                })),
            ));
        }
        let title = if route.global {
            tr("Globale Git-Anbieter")
        } else {
            tr("Git-Verbindungen")
        };
        content = content.child(group(
            section(title).child(
                outlined("git-add", tr("Verbinden"), move || {
                    git::choose_provider(route.global)
                })
                .icon(Glyph::Plus),
            ),
            panel().child(self.block("gitConnections", cx, |data, _| {
                let accounts = rows(data, "gitConnections");
                let mut list = stack();
                if accounts.is_empty() {
                    list = list.child(decorated_row(
                        Some(Glyph::GitFork),
                        tr("Noch keine Git-Verbindungen."),
                        "GitHub, GitLab, Gitea, Forgejo",
                    ))
                }
                for (i, item) in accounts.iter().enumerate() {
                    let config = item.clone();
                    let detail = [text(item, "baseUrl"), text(item, "userName")]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · ");
                    list = list.when(i > 0, |d| d.child(divider())).child(
                        decorated_row(Some(Glyph::GitFork), text(item, "name"), detail).child(
                            launch(format!("git-{i}"), tr("Verwalten"), move || {
                                git::provider_form(config.clone(), route.global)
                            }),
                        ),
                    );
                }
                list
            })),
        ));
        if route.global {
            content = content.child(group(
                section(tr("Netzwerk")),
                panel()
                    .child(self.block("vpnSettings", cx, |data, _| {
                        row("VPN", vpn::status(&data["vpnSettings"])).child(link(
                            route,
                            Detail::Vpn,
                            tr("Verwalten"),
                        ))
                    }))
                    .child(divider())
                    .child(self.block("domainShares", cx, |data, _| {
                        let shares = rows(data, "domainShares");
                        row(
                            tr("Dateifreigaben"),
                            if shares.is_empty() {
                                tr("Noch keine Dateifreigaben.").into()
                            } else {
                                shares
                                    .iter()
                                    .map(|s| text(s, "name"))
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            },
                        )
                        .child(link(
                            route,
                            Detail::Shares,
                            tr("Verwalten"),
                        ))
                    })),
            ));
        }
        content
    }

    fn rules(&self, route: SettingsRoute, cx: &mut Context<Workspace>) -> gpui_kit::Div {
        let model = |data: &Value| {
            let choice = &data["choice"];
            if text(choice, "modelId").is_empty() {
                tr("Ausgeschaltet").to_owned()
            } else {
                text(choice, "modelId").to_owned()
            }
        };
        page()
            .child(group(
                section(tr("Reguläre Chats")),
                panel()
                    .child(self.block("shortChatSettings", cx, |data, _| {
                        let days = &data["shortChatSettings"]["retentionDays"];
                        row(
                            tr("Aufbewahrung"),
                            format!("{} {}", days, tr("Tage ab der letzten eigenen Nachricht")),
                        )
                        .child(link(
                            route,
                            Detail::Retention,
                            tr("Frist ändern"),
                        ))
                    }))
                    .child(divider())
                    .child(
                        row(
                            tr("Systemanweisungen"),
                            tr("Zusätzliche Regeln für alle regulären Chats"),
                        )
                        .child(link(
                            route,
                            Detail::Instructions,
                            tr("Bearbeiten"),
                        )),
                    ),
            ))
            .child(group(
                section(tr("Private Chats")),
                panel().child(self.block("privateChatSettings", cx, |data, _| {
                    row(tr("Modell für private Chats"), model(data)).child(link(
                        route,
                        Detail::Private,
                        tr("Auswählen"),
                    ))
                })),
            ))
            .child(group(
                section(tr("Werkzeuge")),
                panel()
                    .child(self.block("webSettings", cx, |data, _| {
                        let selected = text(&data["webSettings"], "provider");
                        let name = search::PROVIDERS
                            .iter()
                            .find(|(_, id)| *id == selected)
                            .map_or("DuckDuckGo", |(name, _)| *name);
                        row(tr("Websuche"), name).child(link(
                            route,
                            Detail::Web,
                            tr("Anbieter ändern"),
                        ))
                    }))
                    .child(divider())
                    .child(self.block("humanizerSettings", cx, |data, _| {
                        row(
                            tr("Textüberarbeitung"),
                            format!("Humanizer · {}", model(data)),
                        )
                        .child(link(
                            route,
                            Detail::Humanizer,
                            tr("Einrichten"),
                        ))
                    })),
            ))
    }
}

pub(super) fn stack() -> gpui_kit::Div {
    div().w_full().min_w_0().flex().flex_col().flex_shrink_0()
}
pub(super) fn page() -> gpui_kit::Div {
    stack().gap_8().pt_2()
}
pub(super) fn panel() -> gpui_kit::Div {
    stack()
        .rounded_xl()
        .border_1()
        .border_color(color(LINE))
        .px_4()
}
pub(super) fn divider() -> gpui_kit::Div {
    div().w_full().h(px(1.)).bg(color(LINE)).flex_shrink_0()
}
pub(super) fn group(header: gpui_kit::Div, body: gpui_kit::Div) -> gpui_kit::Div {
    stack().gap_3().child(header).child(body)
}
pub(super) fn section(label: &'static str) -> gpui_kit::Div {
    div()
        .flex()
        .flex_wrap()
        .justify_between()
        .items_center()
        .gap_2()
        .child(
            div()
                .text_size(px(17.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(label),
        )
}
pub(super) fn row(title: &str, detail: impl Into<String>) -> gpui_kit::Div {
    decorated_row(None, title, detail)
}
pub(super) fn decorated_row(
    glyph: Option<Glyph>,
    title: &str,
    detail: impl Into<String>,
) -> gpui_kit::Div {
    let detail = detail.into();
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .py(px(14.))
        .min_h(px(64.))
        .child(
            div()
                .flex_1()
                .min_w(px(if glyph.is_some() { 220. } else { 148. }))
                .max_w_full()
                .flex()
                .items_center()
                .gap_3()
                .when_some(glyph, |d, g| {
                    d.child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .rounded_lg()
                            .size(px(40.))
                            .bg(color(TINT))
                            .child(icon(g, 19., ACCENT)),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(15.))
                                .line_height(px(22.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title.to_owned()),
                        )
                        .when(!detail.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_sm()
                                    .line_height(px(20.))
                                    .text_color(color(MUTED))
                                    .child(detail),
                            )
                        }),
                ),
        )
}
pub(super) fn info(message: &'static str) -> gpui_kit::Div {
    div()
        .flex()
        .gap_2()
        .px_1()
        .child(div().pt(px(2.)).child(icon(Glyph::Lock, 15., MUTED)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_sm()
                .line_height(px(20.))
                .text_color(color(MUTED))
                .child(message),
        )
}
pub(super) fn note(message: &'static str) -> gpui_kit::Div {
    div()
        .py_4()
        .text_sm()
        .text_color(color(MUTED))
        .child(message)
}
pub(super) fn outlined(
    id: impl Into<gpui_kit::ElementId>,
    label: &'static str,
    run: impl Fn() + 'static,
) -> Button {
    kit_button(id)
        .outline()
        .h(px(36.))
        .label(label)
        .accessibility_label(label)
        .on_click(move |_, _, _| forms::detail(&run))
}
pub(super) fn launch(
    id: impl Into<gpui_kit::ElementId>,
    label: &'static str,
    run: impl Fn() + 'static,
) -> Button {
    kit_button(id)
        .ghost()
        .h(px(36.))
        .label(label)
        .accessibility_label(label)
        .text_color(color(ACCENT))
        .on_click(move |_, _, _| forms::detail(&run))
}
pub(super) fn link(route: SettingsRoute, path: Detail, label: &'static str) -> Button {
    let dest = route.with_detail(path);
    kit_button(path.path())
        .ghost()
        .h(px(36.))
        .label(label)
        .text_color(color(ACCENT))
        .accessibility_label(format!("{} · {}", dest.heading(), label))
        .on_click(move |_, _, _| dest.navigate())
}
