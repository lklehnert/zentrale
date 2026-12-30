pub(super) mod access;
mod domainshare;
mod overview;
mod search;
mod storage;
pub(super) use overview::list_row;
pub(super) use overview::{connection_list, connection_row, open as overview};
pub(super) use search::open as web_search;
mod vpn;
use super::*;
use forms::{load, rows, text};
use gpui_kit::{
    FontWeight,
    component::{
        button::{Button, ButtonGroup},
        label::Label,
        switch::Switch,
        toolbar::Toolbar,
    },
};
pub(super) use vpn::vpn;

const MEMORY: &str = "updateShortChatMemory";
const USERS: &str = "saveUser";

pub(super) fn pick(items: &[(&str, &str)]) -> Vec<(String, Value)> {
    items
        .iter()
        .map(|(label, key)| (label.to_string(), json!(key)))
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Area {
    Display,
    Models,
    Machines,
    Connections,
    Conversations,
    Accounts,
    Usage,
}

const PERSONAL: &[Area] = &[
    Area::Models,
    Area::Display,
    Area::Machines,
    Area::Connections,
    Area::Conversations,
    Area::Usage,
];
const ADMIN: &[Area] = &[
    Area::Models,
    Area::Machines,
    Area::Connections,
    Area::Conversations,
    Area::Accounts,
    Area::Usage,
];

impl Area {
    fn slug(self) -> &'static str {
        match self {
            Self::Display => "appearance",
            Self::Models => "models",
            Self::Machines => "machines",
            Self::Connections => "connections",
            Self::Conversations => "conversations",
            Self::Accounts => "users",
            Self::Usage => "usage",
        }
    }

    fn title(self) -> &'static str {
        tr(match self {
            Self::Display => "Darstellung",
            Self::Models => "Modelle und Anbieter",
            Self::Machines => "Maschinen und SSH-Schlüssel",
            Self::Connections => "Verbindungen",
            Self::Conversations => "Unterhaltungen",
            Self::Accounts => "Benutzer",
            Self::Usage => "Verbrauch",
        })
    }

    fn glyph(self) -> Glyph {
        match self {
            Self::Display => Glyph::Settings,
            Self::Models => Glyph::Layers,
            Self::Machines => Glyph::Server,
            Self::Connections => Glyph::Link,
            Self::Conversations => Glyph::MessageSquare,
            Self::Accounts => Glyph::User,
            Self::Usage => Glyph::ChartColumn,
        }
    }
}

type SettingLink = (&'static str, &'static str, Glyph, fn(&mut Workspace));

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct SettingsRoute {
    global: bool,
    page: Option<(Area, usize)>,
}

impl SettingsRoute {
    fn index(global: bool) -> Self {
        Self { global, page: None }
    }

    fn selected(self) -> (Area, usize) {
        self.page.unwrap_or((Area::Models, 0))
    }

    fn select(self, area: Area, tab: usize) -> Self {
        Self {
            page: Some((area, tab)),
            ..self
        }
    }

    fn areas(self) -> &'static [Area] {
        if self.global { ADMIN } else { PERSONAL }
    }

    fn tab_slugs(self, area: Area) -> impl Iterator<Item = &'static str> {
        let links = Workspace::settings_links(area, self.global);
        links.iter().map(|&(slug, _, _, _)| slug).chain(
            access::SECTIONS
                .into_iter()
                .filter(move |_| area == Area::Machines)
                .map(access::Section::slug),
        )
    }

    pub(super) fn parse(hash: &str, admin: bool) -> Option<Self> {
        let path = hash.split('?').next()?.trim_end_matches('/');
        if path == "#/settings" {
            return Some(Self::index(false));
        }
        let scoped = path.strip_prefix("#/settings/")?;
        let (scope, rest) = scoped.split_once('/').unwrap_or((scoped, ""));
        let route = match scope {
            "admin" if admin => Self::index(true),
            "personal" => Self::index(false),
            _ => return Some(Self::index(false)),
        };
        let (area, tab) = rest.split_once('/').unwrap_or((rest, ""));
        let Some(&area) = route.areas().iter().find(|item| item.slug() == area) else {
            return Some(route);
        };
        let tab = route
            .tab_slugs(area)
            .position(|slug| slug == tab)
            .unwrap_or(0);
        Some(route.select(area, tab))
    }

    pub(super) fn path(self) -> String {
        let scope = if self.global { "admin" } else { "personal" };
        let mut path = format!("#/settings/{scope}");
        if let Some((area, tab)) = self.page {
            path.push('/');
            path.push_str(area.slug());
            if let Some(slug) = self.tab_slugs(area).nth(tab)
                && (area == Area::Machines
                    || Workspace::settings_links(area, self.global).len() > 1)
            {
                path.push('/');
                path.push_str(slug);
            }
        }
        path
    }

    fn navigate(self) {
        navigate(&self.path());
    }
}

fn segment<const N: usize>(
    id: &'static str,
    labels: [&'static str; N],
    selected: usize,
    cx: &mut Context<Workspace>,
    choose: fn(&mut Workspace, usize, &mut App),
) -> ButtonGroup {
    ButtonGroup::new(id)
        .small()
        .children(labels.into_iter().enumerate().map(|(i, label)| {
            kit_button((id, i))
                .min_h(px(30.))
                .label(label)
                .accessibility_label(label)
                .selected(i == selected)
        }))
        .on_click(cx.listener(move |workspace, active: &Vec<usize>, _, cx| {
            if let Some(&index) = active.first() {
                choose(workspace, index, cx);
                cx.notify();
            }
        }))
}

fn setting_tabs(children: impl IntoIterator<Item = Button>) -> gpui_kit::Div {
    div()
        .flex()
        .flex_shrink_0()
        .flex_wrap()
        .gap_2()
        .pb_2()
        .border_b_1()
        .border_color(color(LINE))
        .children(children)
}

fn setting_tab(
    index: usize,
    name: &'static str,
    glyph: Option<Glyph>,
    active: bool,
    cx: &mut Context<Workspace>,
    select: impl Fn(&mut Workspace) + 'static,
) -> Button {
    control(("settings-tab", index), cx, select)
        .ghost()
        .selected(active)
        .when(active, |button| {
            button.bg(color(TINT)).text_color(color(ACCENT))
        })
        .compact()
        .min_h(px(crate::appearance::CONTROL_HEIGHT))
        .accessibility_label(name)
        .when_some(glyph, |button, glyph| button.child(icon(glyph, 15., MUTED)))
        .child(name)
}

impl Workspace {
    pub(super) fn workspace_storage(&mut self) {
        storage::open();
    }

    pub(super) fn open_settings(&mut self) {
        SettingsRoute::index(false).navigate();
    }

    pub(super) fn close_settings(&mut self) {
        navigate(&self.route.path());
    }

    pub(super) fn appearance(&mut self) {
        SettingsRoute::index(false)
            .select(Area::Display, 0)
            .navigate();
    }

    pub(super) fn enter_settings(&mut self, route: SettingsRoute) {
        forms::abandon();
        dialogs::dismiss();
        self.menu = false;
        self.actions_open = false;
        if route.selected().0 != Area::Machines
            || self
                .settings_route
                .is_none_or(|previous| previous.global != route.global)
        {
            self.settings_access = None;
        }
        self.settings_route = Some(route);
        self.show_settings_tab(route);
    }

    fn show_settings_tab(&mut self, route: SettingsRoute) {
        let (area, tab) = route.selected();
        forms::leave_settings();
        if area == Area::Machines {
            if self.settings_access.is_none() {
                self.open_access(!route.global);
            }
        } else if let Some(&(_, _, _, action)) = Self::settings_links(area, route.global).get(tab) {
            forms::settings(|| action(self));
        }
    }

    pub(super) fn settings_form_closed(&mut self, route: SettingsRoute) {
        if forms::panel().has_attribute("data-parent") {
            return;
        }
        if route.selected().0 == Area::Machines {
            self.refresh_access();
        } else if forms::in_settings() && !forms::is_open() && !forms::loading() {
            self.show_settings_tab(route);
        }
    }

    pub(super) fn search_settings(&mut self) {
        let Some(route) = self.settings_route else {
            return;
        };
        let mut commands = Vec::new();
        let mut add = |page: SettingsRoute, label: &'static str| {
            commands.push(json!({"id":page.path(),"label":label}));
        };
        for &area in route.areas() {
            add(route.select(area, 0), area.title());
            for (tab, &(_, label, _, _)) in
                Self::settings_links(area, route.global).iter().enumerate()
            {
                add(route.select(area, tab), tr(label));
            }
        }
        for (tab, section) in access::SECTIONS.into_iter().enumerate() {
            add(route.select(Area::Machines, tab), section.label());
        }
        palette::open(json!({"commands":commands}), false, |path| navigate(&path));
    }

    fn settings_navigation(
        &self,
        route: SettingsRoute,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let admin = self.account["role"] == "admin";
        let global = route.global;
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .when(admin, |nav| {
                nav.child(div().px_2().pb_4().child(segment(
                    "settings-scope",
                    [tr("Persönlich"), tr("Administration")],
                    usize::from(global),
                    cx,
                    |workspace, index, _| {
                        if let Some(current) = workspace.settings_route
                            && current.global != (index == 1)
                        {
                            let next = SettingsRoute::index(index == 1);
                            match current.page {
                                Some((area, _)) if next.areas().contains(&area) => {
                                    next.select(area, 0).navigate()
                                }
                                _ => next.navigate(),
                            }
                        }
                    },
                )))
            })
            .children(route.areas().iter().map(|&area| {
                let title = if area == Area::Machines {
                    tr("Maschinen & SSH")
                } else {
                    area.title()
                };
                let active = area == route.selected().0 && !compact;
                nav(title, area.glyph(), cx, move |_| {
                    route.select(area, 0).navigate()
                })
                .selected(active)
                .when(active, |button| {
                    button.bg(color(TINT)).text_color(color(ACCENT))
                })
                .when(compact, |b| b.child(icon(Glyph::ChevronRight, 15., MUTED)))
            }))
    }

    pub(super) fn settings(
        &mut self,
        route: SettingsRoute,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let compact = width < 720.;
        let show_navigation = compact && route.page.is_none();
        let editor = forms::in_settings() && (forms::is_open() || forms::loading());
        let loading = forms::loading();
        let return_to_navigation = compact && !show_navigation;
        let back = if return_to_navigation {
            tr("Zurück zu Einstellungen")
        } else {
            tr("Zurück zu Unterhaltungen")
        };
        let sidebar = 238.;
        let padding = if compact { 16. } else { 32. };
        let available =
            (width - if compact { 0. } else { sidebar } - padding * 2.).clamp(64., 840.);
        let body = if show_navigation {
            let _ = forms::panel().remove_attribute("data-positioned");
            self.settings_navigation(route, true, cx).into_any_element()
        } else {
            self.settings_area(route, available, editor, cx)
                .into_any_element()
        };
        div()
            .id("settings")
            .flex()
            .flex_col()
            .size_full()
            .max_h(window.visual_viewport_bounds().size.height)
            .bg(color(SURFACE))
            .child(
                Toolbar::new("settings-header")
                    .min_h(px(58.))
                    .px_4()
                    .border_b_1()
                    .border_color(color(LINE))
                    .child(
                        control("close-settings", cx, move |workspace| {
                            if return_to_navigation {
                                SettingsRoute::index(route.global).navigate();
                            } else {
                                workspace.close_settings();
                            }
                        })
                        .ghost()
                        .icon(Glyph::ArrowLeft)
                        .tooltip(back)
                        .accessibility_label(back),
                    )
                    .content(Label::new(tr("Einstellungen")).text_lg())
                    .content(div().flex_1())
                    .child(
                        control("settings-search", cx, Self::search_settings)
                            .ghost()
                            .icon(Glyph::Search)
                            .disabled(loading)
                            .when(loading, |button| button.cursor_default())
                            .tooltip(tr("Einstellungen durchsuchen"))
                            .accessibility_label(tr("Einstellungen durchsuchen")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(!compact, |row| {
                        row.child(
                            div()
                                .id("settings-sidebar")
                                .w(px(sidebar))
                                .flex_shrink_0()
                                .overflow_y_scroll()
                                .p_3()
                                .border_r_1()
                                .border_color(color(LINE))
                                .bg(color(NAVIGATION))
                                .child(self.settings_navigation(route, false, cx)),
                        )
                    })
                    .child(
                        div()
                            .id(format!("settings-body-{}-{editor}", route.path()))
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .when(!editor || show_navigation, |pane| pane.overflow_y_scroll())
                            .child(
                                div()
                                    .w_full()
                                    .max_w(px(840. + padding * 2.))
                                    .mx_auto()
                                    .p(px(padding))
                                    .when(editor && !show_navigation, |pane| {
                                        pane.h_full().flex().flex_col().min_h_0()
                                    })
                                    .child(body),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn settings_area(
        &self,
        route: SettingsRoute,
        available: f32,
        editor: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let (area, active) = route.selected();
        let links = Self::settings_links(area, route.global);
        let tab = links.get(active).map(|(_, label, _, _)| tr(label));
        let compact = available < 550.;
        let machines = area == Area::Machines;
        let body = if editor {
            forms::settings_view(available, area.title(), tab).into_any_element()
        } else if area == Area::Display {
            display_settings(cx).into_any_element()
        } else if machines && self.settings_access.is_some() {
            self.access_settings(access::SECTIONS[active], cx)
                .into_any_element()
        } else {
            button(tr("Öffnen"), false, cx, move |workspace| {
                workspace.show_settings_tab(route)
            })
            .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap_4()
            .when(editor, |view| view.flex_1().min_h_0())
            .child(
                div()
                    .id("settings-heading")
                    .flex_shrink_0()
                    .role(gpui_kit::Role::Heading)
                    .aria_level(1)
                    .text_size(px(26.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(area.title()),
            )
            .when(links.len() > 1, |view| {
                view.child(setting_tabs(links.iter().enumerate().map(
                    |(index, &(_, label, glyph, _))| {
                        setting_tab(
                            index,
                            tr(label),
                            (!compact).then_some(glyph),
                            active == index,
                            cx,
                            move |_| route.select(area, index).navigate(),
                        )
                    },
                )))
            })
            .when(machines, |view| {
                view.child(access::tabs(route, active, compact, cx))
            })
            .child(body)
    }

    fn settings_links(area: Area, global: bool) -> &'static [SettingLink] {
        match (area, global) {
            (Area::Models, false) => &[
                ("providers", "Meine Anbieter", Glyph::Link, |_| {
                    providers::personal()
                }),
                ("defaults", "Meine Modellstandards", Glyph::Layers, |_| {
                    models::releases::open(true)
                }),
            ],
            (Area::Models, true) => &[
                ("providers", "Globale Anbieter", Glyph::Link, |_| {
                    providers::server()
                }),
                ("releases", "Modellfreigaben", Glyph::Layers, |_| {
                    models::releases::open(false)
                }),
                ("search", "Websuche", Glyph::Search, |_| web_search()),
                ("humanizer", "Humanizer", Glyph::Pencil, |_| {
                    models::humanizer()
                }),
            ],
            (Area::Connections, false) => &[
                ("git", "Git-Verbindungen", Glyph::GitFork, |_| {
                    git::settings()
                }),
                (
                    "git-identity",
                    "Git-Identität",
                    Glyph::User,
                    Self::commit_identity_settings,
                ),
            ],
            (Area::Connections, true) => &[
                ("git", "Globale Git-Anbieter", Glyph::GitFork, |_| {
                    git::providers(true)
                }),
                ("domainshares", "Dateifreigaben", Glyph::Folder, |_| {
                    domainshare::open()
                }),
                ("vpn", "VPN", Glyph::ShieldAlert, |_| vpn()),
            ],
            (Area::Conversations, false) => &[
                ("memory", "Erinnerungen", Glyph::BookOpen, |_| memory()),
                (
                    "workspaces",
                    "Arbeitsverzeichnisse",
                    Glyph::Folder,
                    Self::workspace_storage,
                ),
            ],
            (Area::Conversations, true) => &[
                ("retention", "Aufbewahrung", Glyph::MessageSquare, |_| {
                    short_chat_settings()
                }),
                ("private", "Private Chats", Glyph::Lock, |_| {
                    models::private_settings()
                }),
                ("instructions", "Systemanweisungen", Glyph::BookOpen, |_| {
                    system_prompt()
                }),
                (
                    "python",
                    "Python-Pakete für MicroVMs",
                    Glyph::FileCode,
                    |_| vm_python(),
                ),
            ],
            (Area::Accounts, _) => &[("accounts", "Benutzer verwalten", Glyph::User, |_| {
                overview()
            })],
            (Area::Usage, false) => &[("report", "Mein Verbrauch", Glyph::ChartColumn, |_| {
                report::open(true)
            })],
            (Area::Usage, true) => &[(
                "report",
                "Verbrauch aller Konten",
                Glyph::ChartColumn,
                |_| report::open(false),
            )],
            _ => &[],
        }
    }

    fn commit_identity_settings(&mut self) {
        load(forms::account::IDENTITY, json!({}), |data| {
            let form = forms::account::identity_form(&data["commitIdentity"]).settings_page();
            forms::account::edit_identity(form);
        });
    }
}

fn display_settings(cx: &mut Context<Workspace>) -> gpui_kit::Div {
    use crate::appearance::ThemePreference;

    let display = crate::appearance::current();
    let row = |title: &'static str| {
        div()
            .min_h(px(62.))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .py_2()
            .px_2()
            .border_b_1()
            .border_color(color(LINE))
            .child(Label::new(title))
    };
    let owner = cx.weak_entity();
    div()
        .border_t_1()
        .border_color(color(LINE))
        .child(row(tr("Sprache")).child(segment(
            "settings-language",
            ["Deutsch", "English"],
            usize::from(display.english),
            cx,
            |_, i, cx| {
                let mut display = crate::appearance::current();
                display.english = i == 1;
                display.save();
                apply_theme(cx);
            },
        )))
        .child(
            row(tr("Design")).child(segment(
                "settings-theme",
                ThemePreference::ALL.map(ThemePreference::label),
                ThemePreference::ALL
                    .iter()
                    .position(|mode| *mode == display.preference)
                    .unwrap_or_default(),
                cx,
                |_, i, cx| {
                    let mut display = crate::appearance::current();
                    display.preference = ThemePreference::ALL[i];
                    display.save();
                    apply_theme(cx);
                },
            )),
        )
        .child(
            row(tr("Diagnosedetails im Verlauf")).child(
                Switch::new("settings-diagnostics")
                    .cursor_pointer()
                    .checked(display.diagnostics)
                    .accessibility_label(tr("Diagnosedetails im Verlauf"))
                    .on_change(move |enabled, _, cx| {
                        let mut display = crate::appearance::current();
                        display.diagnostics = *enabled;
                        display.save();
                        let _ = owner.update(cx, |_, cx| cx.notify());
                    }),
            ),
        )
}

pub(super) fn memory() {
    load("shortChatMemory", json!({}), |data| {
        let state = &data["shortChatMemory"];
        let Some(revision) = state["revision"].as_u64() else {
            return Form::new(tr("Erinnerungen"), tr("Schließen"), "", json!({}))
                .settings_page()
                .error(tr("Konto nicht verfügbar."))
                .save();
        };
        let enabled = state["enabled"] == true;
        let form=Form::new(tr("Erinnerungen"),tr("Erinnerungen verwenden"),MEMORY,
            json!({"revision":revision,"action":if enabled {"disable"}else{"enable"}}))
            .settings_page()
            .note(tr("Reguläre Chats senden aktive Erinnerungen an das gewählte Modell. Vorschläge musst du zuerst bestätigen. Private Chats verwenden keine Erinnerungen."));
        add_button(&form.controls, tr("Erinnerung hinzufügen"), move || {
            forms::close();
            edit_memory(revision, &Value::Null, false);
        });

        let entries = rows(state, "entries");
        if entries.is_empty() {
            forms::append(&form.controls, "p", tr("Noch keine Erinnerungen."));
        }
        for (index, entry) in entries.iter().rev().enumerate() {
            let (description, actions) = overview::list_row(&form.controls);
            if entry["pending"] == true {
                forms::append(&description, "strong", tr("Lernvorschlag"));
            }
            forms::append(&description, "span", text(entry, "text"));
            for (name, glyph, delete) in [
                (tr("Bearbeiten"), Glyph::Pencil, false),
                (tr("Löschen"), Glyph::Trash, true),
            ] {
                let item = entry.clone();
                let label = format!("{name}, {} {}", tr("Erinnerung"), index + 1);
                overview::row_icon(&actions, glyph, name, &label, move || {
                    forms::close();
                    edit_memory(revision, &item, delete)
                });
            }
        }
        form.toggle(enabled, |_| memory());
    })
}

fn edit_memory(revision: u64, entry: &Value, delete: bool) {
    let args =
        json!({"revision":revision,"action":if delete{"delete"}else{"save"},"id":entry["id"]});
    let content = text(entry, "text");
    let form = if delete {
        Form::new(tr("Erinnerung löschen"), tr("Löschen"), MEMORY, args).note(content)
    } else {
        let title = if entry.is_null() {
            tr("Erinnerung hinzufügen")
        } else {
            tr("Erinnerung bearbeiten")
        };
        let action = if entry["pending"] == true {
            crate::appearance::variant("Übernehmen", "Accept")
        } else {
            tr("Speichern")
        };
        let form =
            Form::new(title, action, MEMORY, args).multiline("text", tr("Erinnerung"), content);
        form.control::<web_sys::Element>("text")
            .set_attribute("required", "")
            .unwrap();
        form
    };
    form.on_dismiss(memory).show(|_| memory())
}

pub(super) fn account(user: Value, oidc: bool) {
    let existing = !text(&user, "id").is_empty();
    let title = if existing {
        tr("Benutzer bearbeiten")
    } else {
        tr("Benutzer hinzufügen")
    };
    let mut form = Form::new(title, tr("Speichern"), USERS, json!({"input":user}));
    if existing {
        form = form.note(text(&user, "username"));
    } else {
        form = form.field("input.username", tr("Benutzername"), "text", "");
    }
    if oidc && !existing {
        form = form.field("oidcSubject", "OpenID Connect Subject (sub)", "text", "");
    } else if !oidc {
        let (title, kind) = if existing {
            (tr("Neues Passwort (optional)"), "new-password?")
        } else {
            (tr("Passwort"), "new-password")
        };
        form = form.field("password", title, kind, "");
    }
    if user["id"] != "initial-admin" {
        form = form.select(
            "input.role",
            tr("Rolle"),
            pick(&[(tr("Benutzer"), "user"), ("Admin", "admin")]),
            &user["role"],
        );
        if existing {
            form = form.check(
                "input.disabled",
                tr("Konto deaktivieren"),
                user["disabled"] == true,
            );
        }
    }
    form.field(
        "input.name",
        tr("Anzeigename"),
        "blank",
        text(&user, "name"),
    )
    .field(
        "input.monthlyTokenLimit",
        tr("Tokens pro Monat"),
        "tokens",
        &user["monthlyTokenLimit"].to_string(),
    )
    .field(
        "input.monthlyCostLimit",
        tr("USD pro Monat"),
        "cost",
        &user["monthlyCostLimit"].to_string(),
    )
    .note(tr("0 bedeutet kein Limit."))
    .prepare(move |args| {
        use zentrale_engine::config;
        let mut user = args["input"].take();
        let result = config::account(
            &mut user,
            oidc,
            text(args, "oidcSubject"),
            text(args, "password").len(),
        );
        args["input"] = user;
        result.map_err(|why| {
            match why {
                config::USERNAME_ERROR => tr(
                    "Benutzername mit 1-64 Zeichen, beginnend mit einem Buchstaben oder einer Zahl. Erlaubt sind auch Punkt, Bindestrich und Unterstrich.",
                ),
                config::PASSWORD_ERROR => tr("Das Passwort muss 10-1024 Bytes lang sein."),
                "invalid display name" => tr(
                    "Anzeigename mit höchstens 256 Bytes ohne Steuerzeichen eingeben.",
                ),
                "a valid OpenID Connect subject is required" => tr(
                    "OpenID Connect Subject mit höchstens 255 Bytes ohne Steuerzeichen eingeben.",
                ),
                _ => why,
            }
            .into()
        })
    })
    .save()
}

pub(super) fn system_prompt() {
    load("shortChatSystemPrompt", json!({}), |data| {
        Form::new(
            tr("Systemprompt ergänzen"),
            tr("Speichern"),
            "saveShortChatSystemPrompt",
            json!({}),
        )
        .settings_page()
        .multiline(
            "prompt",
            tr("Zusätzliche Anweisungen für reguläre Chats"),
            text(&data, "shortChatSystemPrompt"),
        )
        .note(tr(
            "Diese Anweisungen gelten für alle regulären Unterhaltungen.",
        ))
        .save()
    });
}

pub(super) fn targets(data: &Value) -> Vec<(String, Value)> {
    rows(data, "targets")
        .iter()
        .map(|target| {
            let kind = text(target, "kind");
            let label = if kind == "pool" {
                "Pool"
            } else {
                tr("Maschine")
            };
            let id = text(target, "id");
            let name = text(target, "name");
            (
                format!("{}, {label}", if name.is_empty() { id } else { name }),
                json!(format!("{kind}:{id}")),
            )
        })
        .collect()
}

pub(super) fn grants(user: Value) {
    let args = json!({"id":user["id"]});
    load("grants", args.clone(), move |data| {
        let options = targets(&data);
        let title = format!("{}, @{}", tr("Maschinenfreigaben"), text(&user, "username"));
        if options.is_empty() {
            Form::new(&title, tr("Schließen"), "", json!({}))
                .note(tr("Keine Maschinen oder Pools eingerichtet."))
                .save();
            return;
        }
        Form::new(&title,tr("Speichern"),
            "setTargetGrants",args)
            .note(tr("Bestehende Arbeitsorte bleiben unverändert. Chats benötigen Maschinen mit verwalteter MicroVM."))
            .checks("targets",options,rows(&data,"grants")).save();
    })
}

pub(super) fn short_chat_settings() {
    load("shortChatSettings", json!({}), |data| {
        let settings = &data["shortChatSettings"];
        Form::new(
            tr("Aufbewahrung regulärer Chats"),
            tr("Speichern"),
            "saveShortChatSettings",
            json!({}),
        )
        .settings_page()
        .field(
            "input.retentionDays",
            tr("Chat-Aufbewahrung (Tage)"),
            "days",
            &settings["retentionDays"].to_string(),
        )
        .note(tr("Angeheftete Chats bleiben erhalten. Deine Nachrichten starten die Frist neu. Nach dem Lösen bleibt mindestens die halbe Frist."))
        .save()
    })
}

fn vm_python() {
    load("vmPythonSettings", json!({}), |data| {
        let names = rows(&data["vmPythonSettings"], "packages")
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        Form::new(
            tr("Python-Pakete für MicroVMs"),
            tr("Speichern"),
            "saveVmPythonSettings",
            json!({}),
        )
        .settings_page()
        .field("packages", tr("PyPI-Paketnamen"), "list", &names)
        .note(tr(
            "Paketnamen mit Kommas trennen. Neue MicroVMs übernehmen die Liste.",
        ))
        .save()
    })
}
