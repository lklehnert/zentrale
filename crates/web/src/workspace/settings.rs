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
    component::{button::ButtonGroup, label::Label, switch::Switch},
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
    Area::Display,
    Area::Usage,
    Area::Models,
    Area::Conversations,
    Area::Machines,
    Area::Connections,
];
const ADMIN: &[Area] = &[
    Area::Accounts,
    Area::Usage,
    Area::Models,
    Area::Conversations,
    Area::Machines,
    Area::Connections,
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
        self.page.unwrap_or((self.areas()[0], 0))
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

struct Item {
    route: SettingsRoute,
    title: &'static str,
    group: &'static str,
    glyph: Glyph,
    description: &'static str,
}

impl SettingsRoute {
    fn scope(self) -> &'static str {
        tr(if self.global {
            "Administration"
        } else {
            "Persönlich"
        })
    }

    fn items(self) -> Vec<Item> {
        let mut items = Vec::new();
        for &area in self.areas() {
            let group = match area {
                Area::Usage | Area::Display | Area::Accounts => tr("Allgemein"),
                Area::Models => tr("Modelle und Anbieter"),
                Area::Machines => tr("Rechenumgebungen"),
                _ => area.title(),
            };
            let mut add = |tab, title, glyph, slug| {
                let description = tr(match slug {
                    "appearance" => "Passe die Oberfläche und die Anzeige im Chat an.",
                    "providers" if self.global => "Verwalte die Modellanbieter für alle Konten.",
                    "providers" => "Verbinde eigene Modellanbieter für deine Chats.",
                    "defaults" => "Wähle die Modelle, mit denen neue Chats starten.",
                    "releases" => "Lege fest, welche Modelle die Konten verwenden dürfen.",
                    "search" => "Lege den Suchanbieter für die Websuche in Chats fest.",
                    "humanizer" => "Wähle Modelle für die Prüfung und Überarbeitung von Texten.",
                    "hosts" => {
                        "Bearbeite Maschinen, Jump-Hosts und Hostschlüssel in einer gemeinsamen YAML-Datei."
                    }
                    "pools" => {
                        "Jeder Pool hat eine eigene YAML-Datei und eigene SSH-Schlüssel für seine Mitglieder."
                    }
                    "git" if self.global => "Verwalte die Git-Anbieter für alle Konten.",
                    "git" => "Verbinde deine Konten für den Zugriff auf Git-Repositories.",
                    "git-identity" => {
                        "Dieser Name und diese E-Mail-Adresse erscheinen in deinen Commits."
                    }
                    "domainshares" => "Verwalte den Zugriff auf Dateien im Netzwerk.",
                    "vpn" => "Konfiguriere den VPN-Zugang für Chats.",
                    "memory" => "Sieh nach, was sich Zentrale für künftige Chats merken darf.",
                    "workspaces" => {
                        "Prüfe den Speicherplatz der Arbeitsverzeichnisse deiner Chats."
                    }
                    "retention" => "Lege die Aufbewahrungsdauer für reguläre Chats fest.",
                    "private" => "Lege die verfügbaren Modelle für private Chats fest.",
                    "instructions" => "Ergänze die Anweisungen für alle regulären Chats.",
                    "python" => "Lege die vorinstallierten Pakete für neue MicroVMs fest.",
                    "accounts" => "Verwalte Konten, Rollen, Monatslimits und Maschinenfreigaben.",
                    "report" => "Vergleiche Anfragen, Tokens und Kosten im gewählten Zeitraum.",
                    _ => "",
                });
                items.push(Item {
                    route: self.select(area, tab),
                    title,
                    group,
                    glyph,
                    description,
                });
            };
            match area {
                Area::Display => add(0, area.title(), Glyph::Settings, "appearance"),
                Area::Machines => {
                    for (tab, section) in access::SECTIONS.into_iter().enumerate() {
                        add(tab, section.label(), section.glyph(), section.slug());
                    }
                }
                _ => {
                    for (tab, &(slug, title, glyph, _)) in
                        Workspace::settings_links(area, self.global)
                            .iter()
                            .enumerate()
                    {
                        add(tab, tr(title), glyph, slug);
                    }
                }
            }
        }
        items
    }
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
        let Some(current) = self.settings_route else {
            return;
        };
        let mut commands = Vec::new();
        for global in [current.global, !current.global] {
            if global != current.global && self.account["role"] != "admin" {
                break;
            }
            let route = SettingsRoute::index(global);
            for item in route.items() {
                commands.push(json!({
                    "id":item.route.path(), "label":item.title,
                    "hint":format!("{} · {}", route.scope(), item.group),
                    "keywords":item.description,
                }));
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
        let mut nav = div().flex().flex_col().size_full().min_h_0().p_3().gap_3();
        if self.account["role"] == "admin" {
            nav = nav.child(div().flex().justify_center().child(segment(
                "settings-scope",
                [tr("Persönlich"), tr("Administration")],
                usize::from(route.global),
                cx,
                |workspace, index, _| {
                    let Some(current) = workspace.settings_route else {
                        return;
                    };
                    let next = SettingsRoute::index(index == 1);
                    if next.global != current.global {
                        let same = current.page.and_then(|(area, tab)| {
                            let slug = current.tab_slugs(area).nth(tab)?;
                            let index = next.tab_slugs(area).position(|s| s == slug)?;
                            Some(next.select(area, index))
                        });
                        same.unwrap_or(next).navigate();
                    }
                },
            )));
        }
        nav = nav.child(
            control("settings-search", cx, Self::search_settings)
                .outline()
                .w_full()
                .h(px(36.))
                .justify_start()
                .gap_2()
                .bg(color(SURFACE))
                .text_color(color(MUTED))
                .accessibility_label(tr("Einstellungen durchsuchen"))
                .child(icon(Glyph::Search, 16., MUTED))
                .child(div().flex_1().text_sm().child(tr("Suchen")))
                .when(!compact, |button| {
                    button.child(div().text_xs().text_color(color(MUTED)).child("Ctrl K"))
                }),
        );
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
            .gap(px(2.))
            .pb_3();
        let mut previous = "";
        for item in route.items() {
            if previous != item.group {
                list = list.child(
                    div()
                        .flex_shrink_0()
                        .px_3()
                        .pt(px(if previous.is_empty() { 4. } else { 16. }))
                        .pb_1()
                        .text_xs()
                        .text_color(color(MUTED))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(item.group),
                );
                previous = item.group;
            }
            let active = !compact && route.selected() == item.route.selected();
            let tone = if active { ACCENT } else { MUTED };
            list = list.child(
                control(item.route.path(), cx, move |_| item.route.navigate())
                    .ghost()
                    .w_full()
                    .justify_start()
                    .flex_shrink_0()
                    .gap_3()
                    .h(px(if compact { 44. } else { 34. }))
                    .px_3()
                    .accessibility_label(item.title)
                    .selected(active)
                    .when(active, |button| {
                        button.bg(color(TINT)).text_color(color(ACCENT))
                    })
                    .child(icon(item.glyph, 16., tone))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .truncate()
                            .child(item.title),
                    )
                    .when(compact, |button| {
                        button.child(icon(Glyph::ChevronRight, 15., MUTED))
                    }),
            );
        }
        nav.child(list)
    }

    pub(super) fn settings(
        &mut self,
        route: SettingsRoute,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let compact = width < 740.;
        let directory = compact && route.page.is_none();
        let editor = forms::in_settings() && (forms::is_open() || forms::loading());
        let return_to_navigation = compact && !directory;
        let back = if return_to_navigation {
            tr("Zurück zu Einstellungen")
        } else {
            tr("Zurück zu Unterhaltungen")
        };
        let sidebar = 268.;
        let padding = if compact {
            16.
        } else if width < 980. {
            24.
        } else {
            44.
        };
        let available =
            (width - if compact { 0. } else { sidebar } - padding * 2.).clamp(64., 900.);
        let header = div()
            .flex()
            .items_center()
            .h(px(58.))
            .flex_shrink_0()
            .gap_2()
            .px_4()
            .child(
                control("close-settings", cx, move |workspace| {
                    if return_to_navigation {
                        SettingsRoute::index(route.global).navigate()
                    } else {
                        workspace.close_settings()
                    }
                })
                .ghost()
                .icon(Glyph::ArrowLeft)
                .tooltip(back)
                .accessibility_label(back),
            )
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_lg()
                    .child(tr("Einstellungen")),
            )
            .when(return_to_navigation, |row| {
                row.child(div().flex_1()).child(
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
        shell
            .child(
                div()
                    .id(format!("settings-body-{}-{editor}", route.path()))
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .when(!editor, |view| view.overflow_y_scroll())
                    .child(
                        div()
                            .w_full()
                            .max_w(px(900. + padding * 2.))
                            .mx_auto()
                            .p(px(padding))
                            .when(editor, |view| view.h_full().flex().flex_col().min_h_0())
                            .child(self.settings_area(route, available, editor, cx)),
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
        let item = route
            .items()
            .into_iter()
            .find(|item| item.route.selected() == (area, active))
            .unwrap();
        let body = if editor {
            forms::settings_view(available, area.title(), Some(item.title)).into_any_element()
        } else if area == Area::Display {
            display_settings(available, cx).into_any_element()
        } else if area == Area::Machines && self.settings_access.is_some() {
            self.access_settings(access::SECTIONS[active], cx)
                .into_any_element()
        } else {
            button(tr("Öffnen"), false, cx, move |workspace| {
                workspace.show_settings_tab(route)
            })
            .into_any_element()
        };
        let heading = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_1()
            .pb_4()
            .border_b_1()
            .border_color(color(LINE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .text_color(color(MUTED))
                    .child(icon(
                        if route.global {
                            Glyph::ShieldAlert
                        } else {
                            Glyph::User
                        },
                        14.,
                        MUTED,
                    ))
                    .child(route.scope())
                    .child(icon(Glyph::ChevronRight, 12., MUTED))
                    .child(item.group),
            )
            .child(
                div()
                    .id("settings-heading")
                    .role(gpui_kit::Role::Heading)
                    .aria_level(1)
                    .mt_1()
                    .text_size(px(if available < 500. { 23. } else { 28. }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(item.title),
            )
            .child(
                div()
                    .text_sm()
                    .line_height(px(20.))
                    .text_color(color(MUTED))
                    .child(item.description),
            );
        div()
            .flex()
            .flex_col()
            .gap_4()
            .when(editor, |view| view.flex_1().min_h_0())
            .child(heading)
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

fn theme_preview(dark: bool, split: bool) -> gpui_kit::Div {
    let line = |w, shade| {
        div()
            .w(px(w))
            .max_w_full()
            .h(px(4.))
            .rounded_sm()
            .bg(gpui_kit::rgb(shade))
    };
    let bg = if dark { 0x23242c } else { 0xffffff };
    let ink = if dark { 0x686b7d } else { 0xdadbe5 };
    let muted = if dark { 0x454756 } else { 0xecedf3 };
    div()
        .w_full()
        .h(px(82.))
        .rounded_md()
        .overflow_hidden()
        .bg(gpui_kit::rgb(bg))
        .border_1()
        .border_color(color(LINE))
        .flex()
        .child(
            div()
                .w_1_4()
                .h_full()
                .p_2()
                .flex()
                .flex_col()
                .gap_2()
                .bg(gpui_kit::rgb(if dark || split {
                    0x16171f
                } else {
                    0xf6f6fa
                }))
                .child(line(28., 0x8e81ec))
                .child(line(35., if split { 0x575869 } else { ink }))
                .child(line(24., if split { 0x575869 } else { ink })),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .p_2()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div().flex().justify_end().child(
                        div()
                            .bg(gpui_kit::rgb(if dark { 0x443b78 } else { 0xe7e2ff }))
                            .rounded_md()
                            .p_1()
                            .child(line(44., 0x9688ef)),
                    ),
                )
                .child(line(80., ink))
                .child(line(50., ink))
                .child(div().flex_1())
                .child(
                    div()
                        .w_full()
                        .h(px(12.))
                        .rounded_md()
                        .bg(gpui_kit::rgb(muted)),
                ),
        )
}

fn display_settings(available: f32, cx: &mut Context<Workspace>) -> gpui_kit::Div {
    use crate::appearance::ThemePreference;
    let display = crate::appearance::current();
    let row = |title: &'static str, note: &'static str| {
        div()
            .min_h(px(78.))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_3()
            .py_4()
            .border_b_1()
            .border_color(color(LINE))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .min_w(px(available.min(233.)))
                    .flex_1()
                    .child(Label::new(title))
                    .child(div().text_sm().text_color(color(MUTED)).child(note)),
            )
    };
    let owner = cx.weak_entity();
    let themes = div()
        .flex()
        .w_full()
        .gap(px(if available < 500. { 6. } else { 14. }))
        .children(
            ThemePreference::ALL
                .into_iter()
                .enumerate()
                .map(|(index, preference)| {
                    let selected = display.preference == preference;
                    let name = preference.label();
                    kit_button(("settings-theme", index))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            let mut display = crate::appearance::current();
                            display.preference = preference;
                            display.save();
                            apply_theme(cx);
                            cx.notify();
                        }))
                        .ghost()
                        .flex_1()
                        .h(px(134.))
                        .min_w_0()
                        .px(px(if available < 500. { 5. } else { 10. }))
                        .rounded_lg()
                        .border_1()
                        .border_color(color(if selected { ACCENT } else { LINE }))
                        .when(selected, |button| button.bg(color(TINT)))
                        .accessibility_label(name)
                        .selected(selected)
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(theme_preview(
                                    preference == ThemePreference::Dark,
                                    preference == ThemePreference::System,
                                ))
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .gap_1()
                                        .text_sm()
                                        .when(selected, |row| {
                                            row.text_color(color(ACCENT)).child(icon(
                                                Glyph::Check,
                                                14.,
                                                ACCENT,
                                            ))
                                        })
                                        .child(name),
                                ),
                        )
                }),
        );
    div()
        .flex()
        .flex_col()
        .w_full()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .pb_5()
                .border_b_1()
                .border_color(color(LINE))
                .child(Label::new(tr("Design")))
                .child(themes),
        )
        .child(
            row(tr("Sprache"), tr("Sprache der Menüs und Dialoge")).child(segment(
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
            )),
        )
        .child(
            row(
                tr("Diagnosedetails im Verlauf"),
                tr("Zeige zusätzliche Informationen zu Werkzeugaufrufen."),
            )
            .child(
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
