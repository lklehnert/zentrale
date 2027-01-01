use super::*;
use Area::*;

impl Area {
    fn title(self) -> &'static str {
        tr(match self {
            General => "Allgemein",
            Models => "Modelle & Anbieter",
            Usage => "Verbrauch",
            Work => "Arbeitsumgebung",
            Git => "Git",
            Accounts => "Konten & Rechte",
            Rules => "Chats & Werkzeuge",
            Connections => "Verbindungen",
        })
    }

    fn glyph(self) -> Glyph {
        match self {
            General => Glyph::Settings,
            Models => Glyph::Layers,
            Usage => Glyph::ChartColumn,
            Work => Glyph::Server,
            Git => Glyph::GitFork,
            Accounts => Glyph::User,
            Rules => Glyph::MessageSquare,
            Connections => Glyph::Link,
        }
    }

    fn description(self, global: bool) -> &'static str {
        tr(match self {
            General => "Design, Sprache und Erinnerungen für deine Chats.",
            Models if global => {
                "Hier legst du fest, welche Modelle allen Konten zur Verfügung stehen."
            }
            Models => {
                "Deine Auswahl gilt für neue reguläre Chats. Bestehende Chats behalten ihr Modell."
            }
            Usage if global => {
                "Verbrauch aller Konten. Jeder Modellaufruf zählt den mitgesendeten Verlauf mit."
            }
            Usage => "Bei jedem Modellaufruf zählt auch der mitgesendete Chatverlauf.",
            Work if global => "Gemeinsame Maschinen, Pools und Python-Pakete für neue MicroVMs.",
            Work => "Deine Maschinen, Pools und die Dateien deiner Chats.",
            Git => "Deine Identität für Commits und der Zugriff auf Repositories.",
            Accounts => "Verwalte Konten, Rollen, Monatslimits und Maschinenfreigaben.",
            Rules => "Vorgaben für reguläre und private Chats sowie externe Dienste.",
            Connections => "Git-Anbieter, VPN und Dateifreigaben für alle Konten.",
        })
    }
}

impl SettingsRoute {
    pub(super) fn navigate(self) {
        navigate(&self.path());
    }

    fn scope(self) -> &'static str {
        tr(if self.global {
            "Administration"
        } else {
            "Mein Konto"
        })
    }

    pub(super) fn heading(self) -> &'static str {
        tr(match self.detail {
            None => return self.selected().title(),
            Some(Detail::Memory) => "Erinnerungen",
            Some(Detail::Providers) if self.global => "Globale Anbieter",
            Some(Detail::Providers) => "Meine Anbieter",
            Some(Detail::Defaults) => "Meine Modellstandards",
            Some(Detail::Releases) => "Modellfreigaben",
            Some(Detail::Report) if self.global => "Verbrauch aller Konten",
            Some(Detail::Report) => "Mein Verbrauch",
            Some(Detail::GitProviders) if self.global => "Globale Git-Anbieter",
            Some(Detail::GitProviders) => "Git-Verbindungen",
            Some(Detail::Identity) => "Standard-Identität für Commits",
            Some(Detail::Shares) => "Dateifreigaben",
            Some(Detail::Vpn) => "VPN",
            Some(Detail::Retention) => "Aufbewahrung regulärer Chats",
            Some(Detail::Instructions) => "Systemanweisungen",
            Some(Detail::Private) => "Private Chats",
            Some(Detail::Storage) => "Arbeitsverzeichnisse",
            Some(Detail::Python) => "Python-Pakete für MicroVMs",
            Some(Detail::Web) => "Websuche",
            Some(Detail::Humanizer) => "Textüberarbeitung",
        })
    }

    fn editor(self) -> bool {
        self.detail.is_some() || self.selected() == Accounts
    }

    fn open_editor(self, period: report::Period) {
        forms::settings(|| match self.detail {
            Some(Detail::Memory) => memory(),
            Some(Detail::Providers) if self.global => providers::server(),
            Some(Detail::Providers) => providers::personal(),
            Some(Detail::Defaults | Detail::Releases) => models::releases::open(!self.global),
            Some(Detail::Report) => report::open_range(!self.global, period),
            Some(Detail::GitProviders) => git::providers(self.global),
            Some(Detail::Identity) => load(forms::account::IDENTITY, json!({}), |data| {
                let form = forms::account::identity_form(&data["commitIdentity"]).settings_page();
                forms::account::edit_identity(form);
            }),
            Some(Detail::Shares) => domainshare::open(),
            Some(Detail::Vpn) => vpn(),
            Some(Detail::Retention) => short_chat_settings(),
            Some(Detail::Instructions) => system_prompt(),
            Some(Detail::Private) => models::private_settings(),
            Some(Detail::Storage) => storage::open(),
            Some(Detail::Python) => vm_python(),
            Some(Detail::Web) => web_search(),
            Some(Detail::Humanizer) => models::humanizer(),
            None if self.selected() == Accounts => overview(),
            None => unreachable!(),
        })
    }
}

impl Workspace {
    pub(in crate::workspace) fn workspace_storage(&mut self) {
        storage::open();
    }
    pub(in crate::workspace) fn open_settings(&mut self) {
        SettingsRoute::index(false).navigate();
    }
    pub(in crate::workspace) fn close_settings(&mut self) {
        navigate(&self.route.path());
    }
    pub(in crate::workspace) fn appearance(&mut self) {
        SettingsRoute::index(false).select(General).navigate();
    }

    pub(in crate::workspace) fn enter_settings(&mut self, route: SettingsRoute) {
        forms::abandon();
        dialogs::dismiss();
        self.menu = false;
        self.actions_open = false;
        self.settings_route = Some(route);
        if route.editor() {
            self.preferences.clear();
            route.open_editor(self.preferences.period)
        } else {
            self.refresh_settings()
        }
    }

    pub(in crate::workspace) fn settings_form_closed(&mut self, route: SettingsRoute) {
        if forms::panel().has_attribute("data-parent") || forms::is_open() || forms::loading() {
            return;
        }
        if route.detail.is_some() {
            route.select(route.selected()).navigate();
        } else if route.editor() {
            route.open_editor(self.preferences.period);
        } else {
            self.refresh_settings();
        }
    }

    pub(in crate::workspace) fn search_settings(&mut self) {
        let Some(current) = self.settings_route else {
            return;
        };
        let mut commands = Vec::new();
        for global in [current.global, !current.global] {
            if global && self.account["role"] != "admin" {
                continue;
            }
            let root = SettingsRoute::index(global);
            for &area in root.areas() {
                let route = root.select(area);
                let extra = match area {
                    General => tr("Darstellung, Design, Sprache, Diagnosedetails"),
                    Models => tr("Standardmodell, automatische Prüfung, API-Schlüssel, ChatGPT"),
                    Work => tr("Maschinen, Pools, SSH-Schlüssel, YAML, Speicherplatz"),
                    _ => "",
                };
                commands.push(
                    json!({"id":route.path(),"label":area.title(),"hint":route.scope(),
                    "keywords":format!("{} {extra}",area.description(global))}),
                );
                for &path in area.details(global) {
                    let child = route.with_detail(path);
                    let keywords = match path {
                        Detail::Memory => tr("Gedächtnis, Lernvorschläge, Erinnerungen"),
                        Detail::Identity => tr("Git-Identität, Name, E-Mail, Absender"),
                        Detail::GitProviders => "GitHub, GitLab, Gitea, Forgejo",
                        Detail::Providers => "OpenAI, OpenRouter, ChatGPT, API",
                        Detail::Releases => tr("Katalog, Denkintensität, Modell freigeben"),
                        Detail::Defaults => "Auto-Approver",
                        Detail::Vpn => "WireGuard",
                        Detail::Shares => "DomainShare",
                        Detail::Python => "PyPI, MicroVM",
                        Detail::Instructions => "Systemprompt",
                        Detail::Humanizer => "Humanizer, Smaug",
                        _ => "",
                    };
                    commands.push(json!({"id":child.path(),"label":child.heading(),
                        "hint":format!("{} · {}",route.scope(),area.title()),"keywords":keywords}));
                }
            }
        }
        palette::open(json!({"commands":commands}), false, |path| navigate(&path));
    }

    fn settings_navigation(
        &self,
        route: SettingsRoute,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let mut list = div()
            .id(if route.global {
                "settings-admin"
            } else {
                "settings-personal"
            })
            .flex()
            .flex_col()
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .gap_1()
            .child(
                div()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color(MUTED))
                    .child(
                        tr(if route.global {
                            "Für alle Konten"
                        } else {
                            "Persönlich"
                        })
                        .to_uppercase(),
                    ),
            );
        for &area in route.areas() {
            let active = !compact && area == route.selected();
            let next = route.select(area);
            let tone = if active { ACCENT } else { MUTED };
            list = list.child(
                control(next.path(), cx, move |_| next.navigate())
                    .ghost()
                    .w_full()
                    .h(px(if compact { 52. } else { 44. }))
                    .rounded_lg()
                    .flex_shrink_0()
                    .px_3()
                    .justify_start()
                    .gap_3()
                    .accessibility_label(area.title())
                    .selected(active)
                    .when(active, |b| b.bg(color(TINT)))
                    .child(icon(area.glyph(), 18., tone))
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .text_color(color(if active { ACCENT } else { INK }))
                            .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
                            .child(area.title()),
                    )
                    .when(compact, |b| b.child(icon(Glyph::ChevronRight, 15., MUTED))),
            );
        }
        if self.account["role"] == "admin" {
            let other = SettingsRoute::index(!route.global);
            let label = tr(if route.global {
                "Zu meinem Konto"
            } else {
                "Administration"
            });
            list = list.child(
                div()
                    .mt_4()
                    .pt_4()
                    .border_t_1()
                    .border_color(color(LINE))
                    .child(
                        control("settings-scope", cx, move |_| {
                            if !compact && other.areas().contains(&route.selected()) {
                                other.select(route.selected()).navigate()
                            } else {
                                other.navigate()
                            }
                        })
                        .ghost()
                        .w_full()
                        .h(px(44.))
                        .px_3()
                        .gap_3()
                        .justify_start()
                        .accessibility_label(label)
                        .child(icon(
                            if route.global {
                                Glyph::User
                            } else {
                                Glyph::ShieldAlert
                            },
                            18.,
                            MUTED,
                        ))
                        .child(div().flex_1().text_sm().child(label))
                        .child(icon(Glyph::ChevronRight, 15., MUTED)),
                    ),
            );
        }
        let username = text(&self.account, "username");
        let name = text(&self.account, "name");
        let display = if name.is_empty() { username } else { name };
        let initials = display
            .split_whitespace()
            .filter_map(|s| s.chars().next())
            .take(2)
            .collect::<String>()
            .to_uppercase();
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .px_4()
            .pb_4()
            .gap_5()
            .child(
                control("settings-search", cx, Self::search_settings)
                    .outline()
                    .w_full()
                    .h(px(38.))
                    .justify_start()
                    .gap_2()
                    .bg(color(SURFACE))
                    .accessibility_label(tr("Einstellungen durchsuchen"))
                    .child(icon(Glyph::Search, 16., MUTED))
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .text_color(color(MUTED))
                            .child(tr("Suchen")),
                    )
                    .when(!compact, |b| {
                        b.child(
                            div()
                                .text_xs()
                                .text_color(color(MUTED))
                                .bg(color(CODE))
                                .rounded_md()
                                .px_1()
                                .py(px(2.))
                                .child(tr("Strg K")),
                        )
                    }),
            )
            .child(list)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .border_t_1()
                    .border_color(color(LINE))
                    .pt_4()
                    .px_2()
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .size(px(36.))
                            .bg(color(TINT))
                            .text_color(color(ACCENT))
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(initials),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(display.to_owned()),
                            )
                            .when(!name.is_empty() && name != username, |d| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .text_color(color(MUTED))
                                        .truncate()
                                        .child(username.to_owned()),
                                )
                            }),
                    ),
            )
    }

    pub(in crate::workspace) fn settings(
        &mut self,
        route: SettingsRoute,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let compact = width < 740.;
        let directory = compact && route.page.is_none();
        let sidebar = 280.;
        let padding = if compact {
            18.
        } else if width < 980. {
            24.
        } else {
            44.
        };
        let max_width = if route.detail.is_some() { 900. } else { 784. };
        let available =
            (width - if compact { 0. } else { sidebar } - padding * 2.).clamp(64., max_width);
        let back = if compact && !directory {
            tr("Zurück zu Einstellungen")
        } else {
            tr("Zurück zu Unterhaltungen")
        };
        let header = div()
            .flex()
            .items_center()
            .h(px(if compact { 62. } else { 76. }))
            .flex_shrink_0()
            .gap_2()
            .px_4()
            .child(
                control("close-settings", cx, move |w| {
                    if compact && !directory {
                        if route.detail.is_some() {
                            route.select(route.selected()).navigate()
                        } else {
                            SettingsRoute::index(route.global).navigate()
                        }
                    } else {
                        w.close_settings()
                    }
                })
                .ghost()
                .px_2()
                .h(px(42.))
                .gap_3()
                .tooltip(back)
                .accessibility_label(back)
                .child(icon(Glyph::ArrowLeft, 18., INK))
                .child(div().font_weight(FontWeight::SEMIBOLD).text_lg().child(
                    if compact && route.detail.is_some() {
                        route.selected().title()
                    } else if route.global {
                        tr("Administration")
                    } else {
                        tr("Einstellungen")
                    },
                )),
            )
            .when(compact && !directory, |d| {
                d.child(div().flex_1()).child(
                    control("settings-search-mobile", cx, Self::search_settings)
                        .ghost()
                        .icon(Glyph::Search)
                        .accessibility_label(tr("Einstellungen durchsuchen")),
                )
            });
        let mut shell = div()
            .id("settings")
            .flex()
            .size_full()
            .min_h_0()
            .bg(color(SURFACE))
            .max_h(window.visual_viewport_bounds().size.height);
        if compact {
            shell = shell
                .flex_col()
                .child(header.border_b_1().border_color(color(LINE)));
            if directory {
                let _ = forms::panel().remove_attribute("data-positioned");
                return shell
                    .child(
                        div()
                            .pt_4()
                            .flex_1()
                            .min_h_0()
                            .child(self.settings_navigation(route, true, cx)),
                    )
                    .into_any_element();
            }
        } else {
            shell = shell.child(
                div()
                    .w(px(sidebar))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .h_full()
                    .border_r_1()
                    .border_color(color(LINE))
                    .bg(color(NAVIGATION))
                    .child(header)
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .child(self.settings_navigation(route, false, cx)),
                    ),
            );
        }
        let editor = route.editor();
        let area = route.selected();
        let mut heading = div().flex().flex_col().flex_shrink_0().gap_2().pb_2();
        if route.detail.is_some() && !compact {
            heading = heading.child(
                div().flex().child(
                    control("back-to-group", cx, move |_| route.select(area).navigate())
                        .ghost()
                        .small()
                        .icon(Glyph::ArrowLeft)
                        .label(area.title())
                        .text_color(color(ACCENT)),
                ),
            );
        } else if route.global || !compact {
            heading = heading.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .text_color(color(ACCENT))
                    .font_weight(FontWeight::MEDIUM)
                    .child(icon(
                        if route.global {
                            Glyph::ShieldAlert
                        } else {
                            Glyph::User
                        },
                        15.,
                        ACCENT,
                    ))
                    .child(if route.global {
                        tr("Administration · Für alle Konten")
                    } else {
                        route.scope()
                    }),
            );
        }
        heading = heading
            .child(
                div()
                    .id("settings-heading")
                    .role(gpui_kit::Role::Heading)
                    .aria_level(1)
                    .text_size(px(if compact { 24. } else { 30. }))
                    .font_weight(FontWeight::BOLD)
                    .child(route.heading()),
            )
            .when(route.detail.is_none(), |d| {
                d.child(
                    div()
                        .text_size(px(15.))
                        .line_height(px(22.))
                        .text_color(color(MUTED))
                        .child(area.description(route.global)),
                )
            });
        let body = if editor {
            forms::settings_view(
                available,
                route.heading(),
                match route.detail {
                    Some(Detail::Humanizer) => Some("Humanizer"),
                    Some(Detail::Instructions) => Some(tr("Systemprompt ergänzen")),
                    Some(Detail::Vpn) => Some("WireGuard"),
                    None if area == Accounts => Some(tr("Benutzer")),
                    _ => None,
                },
            )
            .into_any_element()
        } else {
            self.settings_page(route, available, cx).into_any_element()
        };
        shell
            .child(
                div()
                    .id(format!("settings-body-{}", route.path()))
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .when(!editor, |d| d.overflow_y_scroll())
                    .child(
                        div()
                            .w_full()
                            .max_w(px(max_width + padding * 2.))
                            .mx_auto()
                            .p(px(padding))
                            .flex()
                            .flex_col()
                            .gap_4()
                            .when(editor, |d| d.h_full().min_h_0())
                            .child(heading)
                            .child(body),
                    ),
            )
            .into_any_element()
    }
}
