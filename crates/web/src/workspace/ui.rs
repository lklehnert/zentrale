//! Shared navigation, inline actions and pictograms for the conversation views.
use super::*;

pub(super) const PLUS: &str = "M12 5v14M5 12h14";
pub(super) const LOCK: &str =
    "M7 10V7a5 5 0 0 1 10 0v3M6 10h12q2 0 2 2v7q0 2-2 2H6q-2 0-2-2v-7q0-2 2-2ZM12 14v3";
pub(super) const SEARCH: &str = "M18 10.5a7.5 7.5 0 1 1-15 0 7.5 7.5 0 1 1 15 0ZM16 16l5 5";
pub(super) const SETTINGS: &str = "M3 7h3m5 0h10M3 17h10m5 0h3M11 7a2.5 2.5 0 1 1-5 0 2.5 2.5 0 1 1 5 0Zm7 10a2.5 2.5 0 1 1-5 0 2.5 2.5 0 1 1 5 0Z";
pub(super) const CLOSE: &str = "M6 6l12 12M18 6 6 18";
pub(super) const MORE: &str = "M5 11.5a.5.5 0 1 1 0 1 .5.5 0 1 1 0-1Zm7 0a.5.5 0 1 1 0 1 .5.5 0 1 1 0-1Zm7 0a.5.5 0 1 1 0 1 .5.5 0 1 1 0-1Z";
pub(super) const MENU: &str = "M4 6h16M4 12h13M4 18h16";
pub(super) const SEND: &str = "M12 20V4m-7 7 7-7 7 7";
pub(super) const BUBBLE: &str = "M5 4h14q2 0 2 2v10q0 2-2 2H9l-5 3V6q0-2 1-2Z";
pub(super) const PIN: &str = "M9 3h6m-5 0-1 7-4 4v1h14v-1l-4-4-1-7m-2 12v6";
pub(super) const EDIT: &str = "m4 16 12-12a2.8 2.8 0 0 1 4 4L8 20l-5 1ZM14 6l4 4";
pub(super) const FORK: &str = "M5 4v12q0 3 3 3h11M5 12l8-8h6m-4 11 4 4-4 4M16 1l3 3-3 3";
pub(super) const SHIELD: &str = "M12 2 4 5v6q0 7 8 11 8-4 8-11V5ZM12 8v4m0 4v.1";
pub(super) const CLIP: &str =
    "M20 11 11 20A6 6 0 0 1 3 12l9-9a4 4 0 0 1 6 6l-9 9a2 2 0 0 1-3-3l9-9";

pub(super) fn icon(path: &str, size: f32, tone: Tone) -> impl IntoElement {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path d="{path}" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
    );
    gpui::svg()
        .data(svg.as_bytes())
        .text_color(color(tone))
        .size(px(size))
        .flex_shrink_0()
}

pub(super) fn mark(size: f32) -> impl IntoElement {
    gpui::svg()
        .data(include_bytes!("../../brand.svg"))
        .size(px(size))
        .flex_shrink_0()
        .text_color(color(ACCENT))
}

pub(super) fn action(
    label: impl Into<SharedString>,
    path: &'static str,
    cx: &mut Context<Workspace>,
    click: impl Fn(&mut Workspace) + 'static,
) -> impl IntoElement {
    let label = label.into();
    div()
        .id(label.clone())
        .min_w_0()
        .max_w_full()
        .flex()
        .items_center()
        .gap_1()
        .px_2()
        .py_1()
        .text_xs()
        .text_color(color(MUTED))
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(color(TINT)).text_color(color(ACCENT)))
        .child(icon(path, 14., MUTED))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .child(label),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            click(this);
            cx.notify()
        }))
}

pub(super) fn nav(
    label: &'static str,
    path: &'static str,
    cx: &mut Context<Workspace>,
    click: impl Fn(&mut Workspace) + 'static,
) -> impl IntoElement {
    let primary = path == PLUS;
    div()
        .id(label)
        .flex()
        .items_center()
        .gap_3()
        .px_3()
        .h(px(42.))
        .flex_shrink_0()
        .rounded_lg()
        .text_sm()
        .cursor_pointer()
        .when(primary, |d| d.bg(color(ACCENT)).text_color(color(SURFACE)))
        .hover(move |d| d.bg(color(if primary { HOVER } else { TINT })))
        .child(icon(path, 18., if primary { SURFACE } else { INK }))
        .child(label)
        .when(path == SEARCH, |d| {
            d.child(div().flex_1()).child(
                div()
                    .border_1()
                    .border_color(color(LINE))
                    .rounded_md()
                    .px_1()
                    .text_xs()
                    .text_color(color(MUTED))
                    .child("Ctrl K"),
            )
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            click(this);
            cx.notify()
        }))
}

pub(super) fn icon_button(
    path: &'static str,
    cx: &mut Context<Workspace>,
    click: impl Fn(&mut Workspace) + 'static,
) -> impl IntoElement {
    let send = path == SEND;
    div()
        .id(path)
        .flex()
        .items_center()
        .justify_center()
        .size(px(40.))
        .flex_shrink_0()
        .rounded_full()
        .cursor_pointer()
        .when(send, |d| d.bg(color(ACCENT)).text_color(color(SURFACE)))
        .hover(move |d| d.bg(color(if send { HOVER } else { TINT })))
        .child(icon(path, 21., if send { SURFACE } else { INK }))
        .on_click(cx.listener(move |this, _, _, cx| {
            click(this);
            cx.notify()
        }))
}

impl Workspace {
    pub(super) fn private_notice(&self) -> String {
        let Some(chat) = &self.private else {
            return String::new();
        };
        let search = match chat.session.search.as_str() {
            "off" | "" => tr("aus"),
            name => name,
        };
        let details = tr(
            "Verlauf und Dateien werden beim Schließen, bei Verbindungsverlust oder nach 30 Minuten Inaktivität verworfen. Modell- und Suchanbieter können übermittelte Daten verarbeiten.",
        );
        format!("{} {search} · {details}", tr("Suche"))
    }

    pub(super) fn welcome(
        &self,
        narrow: bool,
        disconnected: bool,
        model: &str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let home = self.route == Route::Home;
        let heading = if disconnected {
            tr("Kein Modell verbunden")
        } else if self.private.is_some() && model.is_empty() {
            tr("Verbindung wird aufgebaut …")
        } else {
            tr("Wie kann ich helfen?")
        };
        let mut view = div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .gap_3()
            .pb_4()
            .when(disconnected, |d| d.justify_center())
            .when(!disconnected, |d| d.justify_end())
            .child(mark(if narrow { 38. } else { 50. }))
            .child(
                div()
                    .text_size(px(if narrow { 23. } else { 30. }))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(heading),
            );
        let note = div()
            .text_sm()
            .text_color(color(MUTED))
            .max_w(px(520.))
            .text_center();
        if self.private.is_some() {
            return view.child(note.child(self.private_notice()));
        }
        if disconnected {
            view = view
                .child(note.child(tr("Verbinde einen Modellserver, um Nachrichten zu senden.")));
            if self.account["role"] == "admin" {
                view=view.child(action(tr("Server einrichten"),SETTINGS,cx,|_|{
                    let details=tr("Setze ZENTRALE_CHAT_URL, ZENTRALE_MODEL und bei Bedarf ZENTRALE_API_KEY_FILE vor dem Start des Servers.");
                    actions::inspect(tr("Server einrichten"),details)
                }));
            }
            return view;
        }
        if !home && !model.is_empty() {
            return view;
        }
        let chosen = if home { self.start_model() } else { "" };
        let title = if chosen.is_empty() {
            tr("Modell wählen")
        } else {
            chosen
        };
        let select = action(title.to_owned(), SETTINGS, cx, move |this| {
            if home {
                this.choose_home_model()
            } else {
                this.model("main")
            }
        });
        let options = div()
            .flex()
            .flex_wrap()
            .justify_center()
            .gap_2()
            .child(select)
            .when(home, |d| {
                d.child(action(tr("Privater Chat"), LOCK, cx, Self::start_private))
            });
        view = view.child(options);
        if !chosen.is_empty() {
            let (label, tone) = models::trust("openai");
            view = view.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .text_color(color(tone))
                    .child(icon(SHIELD, 13., tone))
                    .child(label),
            );
        }
        view
    }
}
