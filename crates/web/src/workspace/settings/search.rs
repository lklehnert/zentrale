use super::*;
use web_sys::{HtmlElement, HtmlInputElement, HtmlSelectElement};

impl Form {
    pub(in crate::workspace) fn search_service(self, state: &Value) -> Self {
        let form = self
            .select(
                "provider",
                tr("Suchanbieter"),
                pick(&[
                    ("DuckDuckGo", "duckduckgo"),
                    ("Brave", "brave"),
                    ("SearXNG", "searxng"),
                    ("Parallel (EU, ZDR)", "parallel"),
                    ("Tinfoil (TEE)", "tinfoil"),
                ]),
                &state["provider"],
            )
            .field("key", tr("API-Schlüssel"), "password?", "")
            .check("fast", tr("Fast-Modus"), state["fast"] != false)
            .field("endpoint", "SearXNG-URL", "blank", text(state, "endpoint"))
            .note(tr("Suchbegriffe gehen an den ausgewählten Anbieter."));
        let select: HtmlSelectElement = form.control("provider");
        let key: HtmlInputElement = form.control("key");
        let fast: HtmlInputElement = form.control("fast");
        let endpoint: HtmlInputElement = form.control("endpoint");
        let saved = state["keySet"] == true;
        let saved_index = select.selected_index();
        let update = move |index| {
            let needs_key = matches!(index, 1 | 3 | 4);
            for (input, active) in [
                (&key, needs_key),
                (&fast, index == 3),
                (&endpoint, index == 2),
            ] {
                input.set_disabled(!active);
                input
                    .parent_element()
                    .unwrap()
                    .unchecked_into::<HtmlElement>()
                    .set_hidden(!active);
            }
            key.set_required(needs_key && !(saved && index == saved_index));
            endpoint.set_required(index == 2);
            key.set_value("");
        };
        update(select.selected_index());
        let target = select.clone();
        let change = Closure::<dyn Fn()>::new(move || update(target.selected_index()));
        select.set_onchange(Some(change.into_js_value().unchecked_ref()));
        form
    }
}
