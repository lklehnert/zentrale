//! Shared navigation, inline actions and pictograms for the conversation views.
use super::*;

pub(super) use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::{
    Disableable as _, Icon, Selectable as _, Theme, ThemeMode,
    bubble::{Bubble, BubbleVariant},
    button::{Button, ButtonGroup},
    clipboard::Clipboard,
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
    message::{Message as KitMessage, MessageAlignment, MessageContent, MessageFooter},
    tooltip::TooltipDefaults,
};

gpui_kit::assets::icon_assets!(pub(super) ChatIcons, [
    Plus, Lock, Search, Settings, X, Ellipsis, PanelLeft, ArrowUp, CornerUpRight, MessageSquare, Pin,
    Pencil, GitFork, ShieldAlert, Paperclip, User, ChartColumn, Layers, Server, Key,
    BookOpen, Link, ChevronRight, LoaderCircle, Square, Play, Trash, ArrowLeft, Eye, Download,
    Folder, FileText, Copy, Check, Close, ChevronDown, File, FileArchive, FileBraces, FileCode,
    FileImage, FileMusic, FilePlay, FileSpreadsheet, FileType, ClipboardList, NotebookText, Presentation,
    Activity, Brain, Monitor, Sun, Moon, ChevronLeft, Info, CircleAlert
]);

pub(super) struct ChatAssets;

impl gpui_kit::AssetSource for ChatAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        // GPUI's SVG rasterizer reads its fallback font separately from the text system.
        if path == "fonts/ibm-plex-sans/IBMPlexSans-Regular.ttf" {
            return Ok(Some(Cow::Borrowed(include_bytes!("../../NotoSans.ttf"))));
        }
        ChatIcons.load(path)
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        ChatIcons.list(path)
    }
}

pub(super) fn apply_theme(cx: &mut App) {
    let display = crate::appearance::current();
    gpui_kit::component::set_locale(display.locale());
    TooltipDefaults::new()
        .with_move_transition(false)
        .install(cx);
    Theme::change(
        if display.dark() {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    Theme::update(cx, |theme| {
        theme.font_family = crate::appearance::FONT_FAMILY.into();
        theme.mono_font_family = "JetBrains Mono".into();
        theme.radius = px(crate::appearance::CONTROL_RADIUS);
        theme.focus_ring = false;
        let c = &mut theme.colors;
        c.primary = color(ACCENT).into();
        c.primary_hover = color(HOVER).into();
        c.primary_active = c.primary_hover;
        c.primary_foreground = color(SURFACE).into();
        c.button_primary = c.primary;
        c.button_primary_foreground = c.primary_foreground;
        c.button_primary_hover = c.primary_hover;
        c.button_primary_active = c.primary_active;
        c.button_danger = color((0xb32c36, 0xffaaa5)).into();
        c.button_danger_hover = color((0x982029, 0xffc1bb)).into();
        c.button_danger_active = c.button_danger_hover;
        c.button_danger_foreground = c.primary_foreground;
        c.foreground = color(INK).into();
        c.background = color(BACKGROUND).into();
        c.popover = color(SURFACE).into();
        c.popover_foreground = c.foreground;
        c.accent = color(TINT).into();
        c.accent_foreground = c.primary;
        c.overlay = gpui_kit::hsla(0.66, 0.26, 0.12, if display.dark() { 0.64 } else { 0.38 });
        c.border = color(LINE).into();
        c.input = c.border;
        c.ring = c.primary;
        c.muted = color(CODE).into();
        c.muted_foreground = color(MUTED).into();
        c.secondary = c.muted;
        c.secondary_foreground = c.foreground;
        c.sidebar = color(NAVIGATION).into();
        c.sidebar_accent = c.accent;
        c.sidebar_accent_foreground = c.primary;
        c.sidebar_foreground = c.foreground;
        c.sidebar_border = c.border;
    });
}

pub(super) fn sign_in_preferences() -> impl IntoElement {
    use crate::appearance::{Display, ThemePreference, current};
    use gpui_kit::{
        Anchor,
        component::menu::{DropdownMenu as _, PopupMenuItem},
    };

    let display = current();
    div().absolute().top_4().right_4().child(
        kit_button("login-preferences")
            .ghost()
            .compact()
            .icon(Glyph::Settings)
            .accessibility_label(tr("Sprache und Darstellung"))
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let mut menu = menu.label(tr("Sprache"));
                for (english, label) in [(false, "Deutsch"), (true, "English")] {
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(display.english == english)
                            .on_click(move |_, _, _| {
                                if current().english != english {
                                    Display {
                                        english,
                                        ..current()
                                    }
                                    .save();
                                    forms::reload(Value::Null);
                                }
                            }),
                    );
                }
                menu = menu.separator().label(tr("Design"));
                for preference in ThemePreference::ALL {
                    menu = menu.item(
                        PopupMenuItem::new(preference.label())
                            .checked(display.preference == preference)
                            .on_click(move |_, window, cx| {
                                Display {
                                    preference,
                                    ..current()
                                }
                                .save();
                                apply_theme(cx);
                                window.refresh();
                            }),
                    );
                }
                menu
            }),
    )
}

pub(super) fn icon(glyph: Glyph, size: f32, tone: Tone) -> Icon {
    Icon::new(glyph).with_size(px(size)).text_color(color(tone))
}

fn trust_label(trust: &models::Trust, font_size: f32) -> gpui_kit::Div {
    explained_label(
        trust.parts().into_iter().map(|(text, explanation)| {
            (
                SharedString::from(text),
                explanation.map(SharedString::from),
            )
        }),
        trust.tone,
        font_size,
    )
}

pub(crate) fn explained_label(
    parts: impl IntoIterator<Item = (SharedString, Option<SharedString>)>,
    tone: Tone,
    font_size: f32,
) -> gpui_kit::Div {
    div()
        .flex()
        .items_center()
        .flex_shrink_0()
        .text_color(color(tone))
        .children(parts.into_iter().enumerate().map(|(index, (part, help))| {
            let text = div().text_size(px(font_size)).child(part.clone());
            match help {
                Some(explanation) => kit_button(("trust-term", index))
                    .text()
                    .text_color(color(tone))
                    .accessibility_label(part)
                    .tooltip(explanation)
                    .tooltip_placement(gpui_kit::base::Placement::Bottom)
                    .tooltip_show_delay(std::time::Duration::from_millis(180))
                    .child(
                        text.relative().text_color(color(tone)).child(
                            div()
                                .absolute()
                                .bottom(px(1.))
                                .left_0()
                                .right_0()
                                .border_b_1()
                                .border_dashed()
                                .border_color(color(tone)),
                        ),
                    )
                    .into_any_element(),
                None => text.into_any_element(),
            }
        }))
}

pub(super) fn form_icon(
    button: &web_sys::HtmlButtonElement,
    glyph: Glyph,
    title: &str,
    label: &str,
) {
    use gpui_kit::AssetSource as _;

    button.set_title(title);
    button.set_attribute("aria-label", label).unwrap();
    if let Some(svg) = ChatIcons.load(&glyph.path()).ok().flatten()
        && let Ok(svg) = std::str::from_utf8(&svg)
    {
        button.set_attribute("data-icon", "").unwrap();
        button
            .set_attribute("data-gpui-icon", &glyph.path())
            .unwrap();
        let icon = forms::append(button, "span", "");
        icon.set_attribute("aria-hidden", "true").unwrap();
        icon.set_inner_html(svg);
    } else {
        button.set_text_content(Some(title));
    }
}

pub(super) fn control(
    id: impl Into<gpui_kit::ElementId>,
    cx: &mut Context<Workspace>,
    click: impl Fn(&mut Workspace) + 'static,
) -> Button {
    kit_button(id).on_click(cx.listener(move |this, _, _, cx| {
        click(this);
        cx.notify();
    }))
}

pub(super) fn button(
    label: impl Into<SharedString>,
    primary: bool,
    cx: &mut Context<Workspace>,
    click: impl Fn(&mut Workspace) + 'static,
) -> Button {
    let label = label.into();
    control(label.clone(), cx, click)
        .label(label)
        .max_w_full()
        .when(primary, |b| b.primary())
}

pub(super) fn add_button(parent: &web_sys::Element, caption: &str, click: impl Fn() + 'static) {
    let button = Form::button(parent, tr("+ Hinzufügen"), click);
    style_add_button(&button, caption);
}

pub(super) fn style_add_button(button: &web_sys::HtmlButtonElement, caption: &str) {
    button.set_attribute("data-variant", "accent").unwrap();
    button.set_attribute("aria-label", caption).unwrap();
    button.set_title(caption);
}

pub(crate) fn settings_list_row() -> gpui_kit::Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .min_w_0()
        .gap_2()
        .pb_2()
        .border_b_1()
        .border_color(color(LINE))
}

pub(crate) fn settings_row_description() -> gpui_kit::Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .line_height(px(19.))
}

pub(crate) fn settings_row_actions() -> gpui_kit::Div {
    div().flex().flex_shrink_0().items_center().gap_1()
}

pub(super) fn action(
    label: impl Into<SharedString>,
    glyph: Glyph,
    cx: &mut Context<Workspace>,
    click: impl Fn(&mut Workspace) + 'static,
) -> Button {
    button(label, false, cx, click)
        .ghost()
        .small()
        .compact()
        .icon(icon(glyph, 14., MUTED))
        .text_color(color(MUTED))
}

pub(super) fn nav(
    label: &'static str,
    glyph: Glyph,
    cx: &mut Context<Workspace>,
    click: impl Fn(&mut Workspace) + 'static,
) -> Button {
    let primary = glyph == Glyph::Plus;
    control(label, cx, click)
        .w_full()
        .justify_start()
        .accessibility_label(label)
        .map(|b| if primary { b.primary() } else { b.ghost() })
        .icon(glyph)
        .child(div().min_w_0().flex_1().text_ellipsis().child(label))
        .when(glyph == Glyph::Search, |b| {
            b.child(div().text_xs().text_color(color(MUTED)).child("Ctrl K"))
        })
}

pub(super) fn icon_button(
    glyph: Glyph,
    cx: &mut Context<Workspace>,
    click: impl Fn(&mut Workspace) + 'static,
) -> Button {
    let label = match glyph {
        Glyph::Paperclip => tr("Dateien anhängen"),
        Glyph::X => tr("Schließen"),
        Glyph::Ellipsis => tr("Aktionen"),
        Glyph::Lock => tr("Privater Chat"),
        Glyph::Square => tr("Stoppen"),
        Glyph::Play => tr("Fortsetzen"),
        Glyph::Trash => tr("Jetzt löschen"),
        _ => tr("Unterhaltungen"),
    };
    icon_control(control(label, cx, click), glyph, label)
}

fn icon_control(button: Button, glyph: Glyph, label: &'static str) -> Button {
    button
        .ghost()
        .w(px(40.))
        .h(px(40.))
        .p_0()
        .icon(Icon::new(glyph).with_size(px(19.)))
        .rounded_lg()
        .tooltip(label)
        .accessibility_label(label)
}

pub(super) fn message_actions(text: &str) -> MessageFooter {
    MessageFooter::new()
        .content_inset(false)
        .when(!text.is_empty(), |footer| {
            footer.child(
                Clipboard::new("copy-message")
                    .small()
                    .value(text.to_owned())
                    .tooltip(tr("Kopieren"))
                    .accessibility_label(tr("Kopieren")),
            )
        })
}

pub(super) fn message_action(
    label: &'static str,
    glyph: Glyph,
    cx: &mut Context<Workspace>,
    click: impl Fn(&mut Workspace) + 'static,
) -> Button {
    control(label, cx, click)
        .ghost()
        .small()
        .icon(glyph)
        .tooltip(label)
        .accessibility_label(label)
}

pub(super) fn message(name: &str, text: &str, user: bool) -> KitMessage {
    message_with_content(name, text, user, MessageContent::new())
}

pub(super) fn message_with_content(
    name: &str,
    text: &str,
    user: bool,
    content: MessageContent,
) -> KitMessage {
    let alignment = if user {
        MessageAlignment::End
    } else {
        MessageAlignment::Start
    };
    let bubble = Bubble::new()
        .alignment(alignment)
        .with_variant(if user {
            BubbleVariant::Secondary
        } else {
            BubbleVariant::Ghost
        })
        .when(!user, |b| {
            b.child(
                div()
                    .text_xs()
                    .text_color(color(ACCENT))
                    .child(name.to_owned()),
            )
        })
        .child(
            div()
                .text_size(px(15.))
                .line_height(px(25.))
                .child(response::SelectableRun::plain("message-text", text)),
        );
    KitMessage::new()
        .id("message")
        .alignment(alignment)
        .gap_1()
        .content(content.when(!text.is_empty() || !user, |body| body.bubble(bubble)))
}

impl Workspace {
    fn header_menu(&self, cx: &Context<Self>) -> impl IntoElement {
        self.action_menu(
            icon_control(kit_button("chat-actions"), Glyph::Ellipsis, tr("Aktionen")),
            gpui_kit::Anchor::TopRight,
            cx,
            |key| {
                matches!(
                    key,
                    "/model"
                        | "/thinking"
                        | "/side"
                        | "/terminal"
                        | "/rename"
                        | "/pin"
                        | "privacy"
                        | "/close"
                        | "continue-import"
                        | "/export"
                        | "export"
                        | "branches"
                        | "/share"
                        | "jobs"
                        | "usage"
                        | "review"
                        | "parent"
                        | "archive"
                        | "delete"
                )
            },
        )
    }

    fn chat_model(&self) -> (&str, &str) {
        if let Some(p) = &self.private {
            return (&p.session.provider_kind, &p.session.model);
        }
        if let Some(draft) = &self.private_draft {
            return (
                forms::text(&draft.model, "providerKind"),
                forms::text(&draft.model, "modelId"),
            );
        }
        let main = &self.chat.conversation_models["main"];
        (
            forms::text(main, "providerKind"),
            forms::text(main, "modelId"),
        )
    }

    pub(super) fn chat_header(
        &self,
        chat: &Conversation,
        narrow: bool,
        writable: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let private = self.private.as_ref();
        let agent = chat.agent.as_ref();
        let home = self.private_draft.is_some() || self.route == Route::Home && private.is_none();
        let mut title = agent
            .map(|item| item.display_name(tr))
            .unwrap_or_else(|| tr("Unterhaltungen").into());
        if private.is_some() || self.private_draft.is_some() {
            title = tr("Privater Chat").into();
        }
        if !chat.workspace_name.is_empty() {
            title = format!("{}  /  {title}", chat.workspace_name);
        }
        let (kind, model) = self.chat_model();
        let network = self.current_network();
        let trust = models::trust(kind, model);
        let show_network = writable && private.is_none() && chat.permission == "owner";
        let network_caption = match (show_network, network) {
            (false, Network::Vpn) => "VPN, ",
            (false, Network::Tor) => "Tor, ",
            _ => "",
        };
        let mut caption = format!(", {model}");
        let provider = forms::text(&chat.conversation_models["main"], "providerName");
        if !matches!(provider, "" | "Chat Completions") {
            caption.push_str(", ");
            caption.push_str(provider);
        }
        let security_line = || {
            div()
                .flex()
                .items_center()
                .min_w_0()
                .gap_1()
                .text_xs()
                .text_color(color(trust.tone))
                .child(icon(trust.glyph, 13., trust.tone))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .min_w_0()
                        .overflow_hidden()
                        .child(network_caption)
                        .child(trust_label(&trust, 12.))
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(caption.clone()),
                        ),
                )
        };
        let mut row = div()
            .flex()
            .items_center()
            .when(narrow, |d| {
                d.gap_1()
                    .px_2()
                    .h(px(48.))
                    .child(icon_button(Glyph::PanelLeft, cx, |w| {
                        forms::dismiss_command();
                        w.menu = !w.menu;
                    }))
            })
            .when(!narrow, |d| d.gap_3().px_4().h(px(64.)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_base()
                            .font_weight(gpui_kit::FontWeight::BOLD)
                            .child(if home { tr("Neuer Chat").into() } else { title }),
                    )
                    .when(!narrow && !model.is_empty(), |d| d.child(security_line())),
            )
            .when(!narrow && show_network, |d| {
                d.child(self.network_switch(cx))
            });
        let mut show_actions = !home;
        if let Some(p) = private {
            if p.session.busy {
                row = row.child(icon_button(Glyph::Square, cx, Self::stop_private));
                show_actions = false;
            }
        } else if let Some(a) = agent.filter(|_| !home && writable) {
            let args = json!({"agentId":a.id});
            match a.status.as_str() {
                "running" | "waiting" => {
                    row = row.child(icon_button(Glyph::Square, cx, move |w| {
                        w.request(STOP, args.clone())
                    }));
                    show_actions = false;
                }
                "stopped" | "error" | "interrupted" if chat.retry_input().is_none() => {
                    row = row.child(icon_button(Glyph::Play, cx, move |w| {
                        w.request(RESUME, args.clone())
                    }));
                }
                _ => {}
            }
        }
        if show_actions {
            row = row.child(self.header_menu(cx));
        }
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .bg(color(SURFACE))
            .border_b_1()
            .border_color(color(LINE))
            .child(row)
            .when(narrow && (!model.is_empty() || show_network), |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px_4()
                        .pb_2()
                        .when(!model.is_empty(), |d| d.child(security_line()))
                        .when(show_network, |d| d.child(self.network_switch(cx))),
                )
            })
    }

    pub(super) fn current_network(&self) -> Network {
        if let Some(chat) = self.private.as_ref() {
            return chat.network;
        }
        if let Some(draft) = &self.private_draft {
            return draft.network;
        }
        if self.route == Route::Home {
            return self.home_network;
        }
        self.chat.agent.as_ref().map_or(Network::Direct, |a| {
            a.network.unwrap_or(if a.require_vpn {
                Network::Vpn
            } else {
                Network::Direct
            })
        })
    }

    pub(super) fn network_switch(&self, cx: &mut Context<Self>) -> ButtonGroup {
        let current = self.current_network();
        let disabled = self.offline
            || self.pending.is_some()
            || self
                .chat
                .agent
                .as_ref()
                .is_some_and(|a| matches!(a.status.as_str(), "running" | "waiting"));
        let modes: &[Network] = if self.private_draft.is_some() {
            &[Network::Vpn, Network::Tor]
        } else {
            &Network::ALL
        };
        ButtonGroup::new("network")
            .small()
            .disabled(disabled)
            .children(modes.iter().copied().map(|mode| {
                let label = network_label(mode);
                kit_button(label)
                    .when(disabled, |button| button.cursor_default())
                    .label(label)
                    .accessibility_label(label)
                    .selected(mode == current)
            }))
            .on_click(cx.listener(move |this, selected: &Vec<usize>, _, cx| {
                let Some(&mode) = selected.first().and_then(|i| modes.get(*i)) else {
                    return;
                };
                this.set_network(mode, false);
                cx.notify();
            }))
    }

    pub(super) fn set_network(&mut self, mode: Network, toggle: bool) {
        if self.private.is_some() {
            return;
        }
        if let Some(draft) = &mut self.private_draft {
            if mode != Network::Direct {
                draft.network = mode;
            }
            return;
        }
        if self.route == Route::Home {
            self.home_network = if toggle {
                self.home_network.toggle(mode)
            } else {
                mode
            };
        } else if (toggle || mode != self.current_network())
            && let Some(a) = &self.chat.agent
        {
            self.request(
                "setConversationVPN",
                json!({"id":a.id,"network":mode,"toggle":toggle}),
            );
        }
    }

    pub(super) fn private_notice(&self) -> String {
        let Some(chat) = &self.private else {
            return String::new();
        };
        let search = match chat.session.search.as_str() {
            "off" | "" => tr("aus"),
            "on" => tr("an"),
            name => name,
        };
        let details = tr(
            "Verlauf und Dateien werden beim Schließen, bei Verbindungsverlust oder nach 30 Minuten Inaktivität verworfen. Modell- und Suchanbieter können übermittelte Daten verarbeiten.",
        );
        format!("{} {search}. {details}", tr("Suche"))
    }

    pub(super) fn private_details(&mut self) {
        dialogs::notice(tr("Privater Chat"), &self.private_notice());
    }

    pub(super) fn composer_model(&self, narrow: bool, cx: &mut Context<Self>) -> Button {
        let home = self.route == Route::Home || self.private_draft.is_some();
        let model = if home {
            self.start_model()
        } else {
            self.chat_model().1
        };
        let title = if model.is_empty() {
            tr("Modell wählen")
        } else {
            model
        };
        let short = title.rsplit('/').next().unwrap_or(title);
        let mut label: String = short.chars().take(if narrow { 22 } else { 42 }).collect();
        if label.len() < short.len() {
            label.push('…');
        }
        action(label, Glyph::Layers, cx, move |this| {
            forms::command(|| {
                if home {
                    this.choose_home_model();
                } else {
                    this.model("main");
                }
            })
        })
        .accessibility_label(format!("{}, {title}", tr("Modell wählen")))
    }

    pub(super) fn welcome(
        &self,
        narrow: bool,
        disconnected: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let home = self.route == Route::Home || self.private_draft.is_some();
        let (_, model) = self.chat_model();
        let private = self.private.is_some();
        let private_draft = self.private_draft.as_ref();
        let heading = if disconnected {
            tr("Kein Modell verbunden")
        } else if private && model.is_empty() {
            tr("Verbindung wird aufgebaut …")
        } else if private_draft.is_some() {
            tr("Privater Chat")
        } else {
            tr("Wie kann ich helfen?")
        };
        let mut view = Empty::new()
            .flex_1()
            .px_0()
            .pb_3()
            .when(!disconnected, |d| d.justify_end())
            .header(
                EmptyHeader::new()
                    .title(
                        EmptyTitle::new()
                            .text_size(px(if narrow { 26. } else { 34. }))
                            .line_height(px(if narrow { 31. } else { 41. }))
                            .child(heading),
                    )
                    .when_some(
                        if disconnected {
                            Some(tr("Verbinde einen Modellserver, um Nachrichten zu senden."))
                        } else if private || private_draft.is_some() {
                            Some(tr("Dieser Chat wird beim Schließen gelöscht."))
                        } else {
                            None
                        },
                        |header, note| header.description(EmptyDescription::new().child(note)),
                    ),
            );
        if private {
            return view;
        }
        if disconnected {
            if self.account["role"] == "admin" {
                view = view.child(div().child(button(tr("Server einrichten"), true, cx, |_| {
                    providers::server()
                })));
            }
            return view;
        }
        if home && !self.start_model().is_empty() {
            let provider = if let Some(draft) = private_draft {
                &draft.model
            } else if self.home_model.is_object() {
                &self.home_model
            } else {
                &self.index.start
            };
            let trust = models::trust(forms::text(provider, "providerKind"), self.start_model());
            view = view.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_sm()
                    .text_color(color(trust.tone))
                    .child(icon(trust.glyph, 14., trust.tone))
                    .child(trust_label(&trust, 14.)),
            );
        }
        if home && narrow {
            view = view.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(self.network_switch(cx))
                    .child(action(
                        tr("Privater Chat"),
                        Glyph::Lock,
                        cx,
                        Self::start_private,
                    )),
            );
        }
        view
    }
}

fn network_label(mode: Network) -> &'static str {
    match mode {
        Network::Direct => tr("Kein VPN"),
        Network::Vpn => "VPN",
        Network::Tor => "Tor",
    }
}
