use super::*;
use web_sys::{HtmlElement, HtmlSelectElement};

const LIST: &str = "domainShares";
const SAVE: &str = "saveDomainShare";

pub(super) fn open() {
    load(LIST, json!({}), |data| {
        let list = connection_list(tr("Dateifreigaben"));
        let accounts = Rc::new(rows(&data, "accounts").to_vec());
        let available_accounts = accounts.clone();
        add_button(&list, tr("Dateifreigabe hinzufügen"), move || {
            forms::close();
            edit(&Value::Null, &available_accounts);
        });
        let shares = rows(&data, LIST);
        if shares.is_empty() {
            forms::append(&list, "p", tr("Noch keine Dateifreigaben."));
        }
        for share in shares {
            let (item, accounts) = (share.clone(), accounts.clone());
            connection_row(
                &list,
                text(share, "name"),
                text(share, "endpoint"),
                move || {
                    forms::close();
                    edit(&item, &accounts);
                },
            );
        }
    });
}

fn edit(share: &Value, accounts: &[Value]) {
    let id = text(share, "id").to_owned();
    let restricted = share["restricted"] == true;
    let excluded = rows(share, "excludedUserIds");
    let mode = if restricted {
        "allow"
    } else if excluded.is_empty() {
        "all"
    } else {
        "exclude"
    };
    let selected = if restricted {
        rows(share, "userIds")
    } else {
        excluded
    };
    let option = |user: &Value| (text(user, "username").to_owned(), user["id"].clone());
    let test_users = std::iter::once((tr("Konto auswählen").into(), json!(""))).chain(
        accounts
            .iter()
            .filter(|user| user["disabled"] != true)
            .map(option),
    );
    let mut form = Form::new(
        if id.is_empty() {
            tr("Dateifreigabe hinzufügen")
        } else {
            text(share, "name")
        },
        tr("Speichern"),
        SAVE,
        json!({"input":{"id":id}}),
    )
    .on_dismiss(open)
    .field("input.name", tr("Name"), "text", text(share, "name"))
    .field(
        "input.endpoint",
        tr("HTTPS-Adresse"),
        "url",
        text(share, "endpoint"),
    )
    .field(
        "input.token",
        tr("Agent-Token"),
        if share["tokenSet"] == true {
            "password?"
        } else {
            "password"
        },
        "",
    )
    .select(
        "input.access",
        tr("Zugriff"),
        pick(&[
            (tr("Alle Benutzer"), "all"),
            (tr("Ausgewählte Benutzer"), "allow"),
            (tr("Ausgewählte Benutzer ausschließen"), "exclude"),
        ]),
        &json!(mode),
    )
    .checks("input.accounts", accounts.iter().map(option), selected)
    .note(tr(
        "DomainShare prüft bei jedem Zugriff das gleichnamige AD-Konto.",
    ))
    .select(
        "userId",
        tr("Konto für Verbindungstest"),
        test_users,
        &json!(""),
    );
    Form::action(&form.controls, tr("Verbindung testen"), "test");
    if !id.is_empty() {
        form = form.secondary(tr("Dateifreigabe löschen"), move || {
            Form::new(
                tr("Dateifreigabe löschen"),
                tr("Löschen"),
                "deleteDomainShare",
                json!({"id":id}),
            )
            .note(tr(
                "Zentrale entfernt die Freigabe und das gespeicherte Agent-Token.",
            ))
            .show(|_| open());
        });
    }

    let access: HtmlSelectElement = form.control("input.access");
    let checkboxes = form
        .controls
        .query_selector_all("input[name='input.accounts']")
        .unwrap();
    let sync = move |access: &HtmlSelectElement| {
        for i in 0..checkboxes.length() {
            let control: HtmlElement = checkboxes.item(i).unwrap().unchecked_into();
            if let Some(label) = control.parent_element() {
                label
                    .unchecked_into::<HtmlElement>()
                    .set_hidden(access.selected_index() == 0);
            }
        }
    };
    sync(&access);
    let selection = access.clone();
    let change = Closure::<dyn Fn()>::new(move || sync(&selection));
    access.set_onchange(Some(change.into_js_value().unchecked_ref()));

    form.execute(
        |args, action| async move {
            use forms::Submitted;
            if action != "test" {
                return crate::browser::post(SAVE, args)
                    .await
                    .map(Submitted::Finish);
            }
            let reply = crate::browser::post("testDomainShare", args).await?;
            let entries = reply["testDomainShare"]["entries"]
                .as_u64()
                .unwrap_or_default();
            let label = if entries == 0 {
                tr("Verbindung OK. Für diesen Benutzer sind keine Einträge sichtbar.").to_owned()
            } else {
                format!("{}, {entries}", tr("Verbindung OK. Sichtbare Einträge"))
            };
            Ok(Submitted::Status(label))
        },
        |_| open(),
    );
}
