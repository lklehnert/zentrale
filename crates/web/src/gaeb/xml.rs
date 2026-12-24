use super::*;
use web_sys::{DomParser, Element, SupportedType, js_sys::decode_uri_component};

// Never mount nodes from this document. Only the vocabulary of a detached,
// namespace-matched GAEB document is considered, even inside XHTML text.
#[derive(Clone, Default)]
struct Xml(Option<Element>);

impl Xml {
    fn parse(source: &str) -> Option<Self> {
        let lower = source.to_ascii_lowercase();
        if lower.contains("<!doctype") || lower.contains("<!entity") {
            return None;
        }
        let doc = DomParser::new()
            .ok()?
            .parse_from_string(source, SupportedType::ApplicationXml)
            .ok()?;
        let root = doc.document_element()?;
        if root.local_name() != "GAEB" || doc.get_elements_by_tag_name("parsererror").length() != 0
        {
            return None;
        }
        if let Some(ns) = root.namespace_uri() {
            let ns = ns.to_ascii_lowercase();
            let rest = ns
                .strip_prefix("https://")
                .or_else(|| ns.strip_prefix("http://"))?;
            if !rest
                .strip_prefix("www.")
                .unwrap_or(rest)
                .starts_with("gaeb.de/gaeb_da_xml/")
            {
                return None;
            }
        }
        Some(Self(Some(root)))
    }
    fn children(&self) -> impl Iterator<Item = Self> {
        self.0.iter().flat_map(|el| {
            let list = el.children();
            let ns = el.namespace_uri();
            (0..list.length())
                .filter_map(move |i| list.item(i))
                .filter(move |n| n.namespace_uri() == ns)
                .map(|n| Self(Some(n)))
        })
    }
    fn tag(&self) -> String {
        self.0.as_ref().map(Element::local_name).unwrap_or_default()
    }
    fn child(&self, names: &str) -> Self {
        self.children()
            .find(|c| names.split_whitespace().any(|name| name == c.tag()))
            .unwrap_or_default()
    }
    fn all(&self, name: &str) -> Vec<Self> {
        let Some(el) = &self.0 else { return vec![] };
        let Ok(list) = el.get_elements_by_tag_name_ns(el.namespace_uri().as_deref(), name) else {
            return Vec::new();
        };
        (0..list.length()).map(|i| Self(list.item(i))).collect()
    }
    fn text(&self) -> String {
        let text = self
            .0
            .as_ref()
            .and_then(|el| el.text_content())
            .unwrap_or_default();
        match text.trim() {
            "…" => String::new(),
            value => value.to_owned(),
        }
    }
    fn value(&self, names: &str) -> String {
        names
            .split_whitespace()
            .map(|name| self.child(name).text())
            .find(|s| !s.is_empty())
            .unwrap_or_default()
    }
    fn attr(&self, name: &str) -> String {
        self.0
            .as_ref()
            .and_then(|el| el.get_attribute(name))
            .unwrap_or_default()
    }
    fn or(&self, other: &Self) -> Self {
        if self.0.is_some() { self } else { other }.clone()
    }
    fn comment(&self, marker: &str) -> bool {
        self.0.as_ref().is_some_and(|el| {
            let list = el.child_nodes();
            (0..list.length())
                .filter_map(|i| list.item(i))
                .any(|node| node.node_type() == 8 && node.node_value().as_deref() == Some(marker))
        })
    }
    fn item(&self, oz: String) -> Row {
        let desc = self.child("Description").or(self);
        let outline = desc
            .all("OutlTxt")
            .into_iter()
            .next()
            .unwrap_or_else(|| desc.child("OutlineText LblTx"));
        let detail = desc
            .all("DetailTxt")
            .into_iter()
            .next()
            .unwrap_or_else(|| desc.child("Text TextOutlTxt"));
        let price = self.child("UP NetPrice OfferPrice");
        let pending = price.comment("sortsys:price-pending");
        let qty = self.child("QtyDeterm");
        let text = if detail.0.is_some() {
            detail.text()
        } else {
            qty.all("QTakeoff")
                .iter()
                .map(takeoff)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let costs = self
            .all("CostApproach")
            .iter()
            .map(|c| {
                [
                    c.attr("Key"),
                    c.value("CostApproachQty"),
                    c.value("CostApproachQU"),
                    c.value("Value"),
                ]
            })
            .collect();
        Row {
            oz,
            title: first([outline.text(), self.value("ArtNo ShortText")]),
            desc: text,
            node: detail.0,
            costs,
            qty: first([self.value("BillQty Qty"), qty.value("Qty")]),
            unit: self.value("QU"),
            price: if pending { String::new() } else { price.text() },
            basis: self.value("PriceBasis"),
            amount: if pending {
                String::new()
            } else {
                self.value("IT")
            },
            provisional: !self.value("Provis").is_empty(),
            ..Row::default()
        }
    }
    fn note(&self) -> Row {
        let detail = self.child("Description DetailAddText").or(self);
        Row {
            kind: Kind::Note,
            title: self.value("PerfLbl OutlineAddText"),
            desc: detail.text(),
            node: detail.0,
            ..Row::default()
        }
    }
    fn collect(&self, doc: &mut Bill, prefix: &str, depth: usize) -> Option<()> {
        if depth > 48 {
            return None;
        }
        for c in self.children() {
            if doc.rows.len() >= 100000 {
                return None;
            }
            let tag = c.tag();
            match tag.as_str() {
                "BoQCtgy" | "Item" | "MarkupItem" | "OrderItem" => {
                    let part = first([c.attr("RNoPart").trim().to_owned(), c.value("OrderPosNo")]);
                    let path = join(&[prefix, &part], ".");
                    let oz = format!("{}{}", path, c.attr("RNoIndex").trim());
                    if tag == "BoQCtgy" {
                        doc.rows.push(Row {
                            kind: Kind::Group,
                            oz,
                            title: c.value("LblTx"),
                            amount: c.child("Totals").value(NET),
                            ..Row::default()
                        });
                        c.collect(doc, &path, depth + 1)?;
                    } else {
                        doc.rows.push(c.item(oz));
                    }
                }
                "Remark" | "PerfDescr" | "AddText" | "Preface" | "Note" => doc.rows.push(c.note()),
                "BoQBody" | "Itemlist" | "ItemList" | "OrderItems" | "Lot" => {
                    c.collect(doc, prefix, depth + 1)?
                }
                _ => (),
            }
        }
        Some(())
    }
}

const NET: &str = "TotAfterDisc TotalNet Total";
fn first<const N: usize>(values: [String; N]) -> String {
    values
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or_default()
}

// REB 23.003 formulae are labels only. Do not evaluate the expression.
fn takeoff(el: &Xml) -> String {
    let s = el.attr("Row");
    let row: Vec<_> = s.chars().collect();
    let part = |a: usize, b: usize| {
        row.get(a..b.min(row.len()))
            .unwrap_or_default()
            .iter()
            .collect::<String>()
            .trim()
            .to_owned()
    };
    if row.get(11) == Some(&'*') {
        return part(13, 69);
    }
    if row.len() < 75 || part(29, 31) != "91" {
        return s.trim().into();
    }
    let factor = part(22, 29);
    let mut expr = part(31, 69).trim_end_matches('=').to_owned();
    if !factor.is_empty() && factor != "1000" {
        expr = format!("({factor} / 1000) × ({expr})")
    }
    join(&[&part(69, 75), &part(13, 22), &expr], " · ")
}

// Optional DA84 fields are percent-encoded comments in Sortsys offers.
// Skip CDATA as a unit and subject the expanded document to the same checks.
fn offer(mut source: &str) -> Option<Xml> {
    let mut out = String::new();
    while let Some(i) = source.find("<!") {
        out.push_str(&source[..i]);
        source = &source[i..];
        let end = if source.starts_with("<![CDATA[") {
            "]]>"
        } else if source.starts_with("<!--") {
            "-->"
        } else {
            return None;
        };
        let (token, rest) = source.split_once(end)?;
        if let Some(data) = token.strip_prefix("<!--sortsys:offer-field:v1:") {
            let field = decode_uri_component(data).ok()?.as_string()?;
            let tag = field
                .strip_prefix('<')?
                .split([' ', '\n', '\r', '\t', '/', '>'])
                .next()?
                .rsplit(':')
                .next()?;
            if !matches!(tag, "QU" | "Description" | "LblTx" | "OWN") {
                return None;
            }
            out.push_str(&field);
        } else {
            out.push_str(token);
            out.push_str(end)
        }
        source = rest;
    }
    out.push_str(source);
    Xml::parse(&out)
}

fn role(key: &str) -> &'static str {
    match key {
        "OWN" => "Auftraggeber",
        "CTR" => "Bieter / Auftragnehmer",
        "CnstSite" => "Baustelle",
        "InvoiceCreator" => "Rechnungssteller",
        "InvoiceRecipient" | "InvoiceInfo" => "Rechnungsempfänger",
        "SupplierInfo" => "Lieferant",
        "CustomerInfo" => "Kunde",
        "PlannerInfo" | "Planer" => "Planer",
        "Architect" => "Architekt",
        "DeliveryPlaceInfo" | "DlvyAdr" => "Lieferanschrift",
        "Awarder" => "Vergabestelle",
        _ => "Anschrift",
    }
}

pub(super) fn parse(text: &str) -> Option<Bill> {
    let mut root = Xml::parse(text)?;
    let ns = root.0.as_ref()?.namespace_uri().unwrap_or_default();
    let native = ns.split('/').find_map(|s| {
        s.strip_prefix("DA")
            .filter(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))
    });
    if native == Some("84") && root.comment("sortsys:editable-offer:v1") {
        root = offer(text)?;
    }
    let body = root.child("Award QtyDeterm Invoice Order");
    body.0.as_ref()?;
    let dp = body.value("DP");
    if native.is_some_and(|phase| !dp.is_empty() && dp != phase) {
        return None;
    }
    let mut doc = Bill::new("GAEB DA XML", native.map(str::to_owned).unwrap_or(dp))?;
    let header = root.child("GAEBInfo");
    let project = root.child("PrjInfo").or(&body.child("PrjInfo"));
    let award = body.child("AwardInfo QtyDetermInfo OrderInfo");
    let invoice = body.child("InvoiceHeader");
    let books = body.all("BoQ");
    let book = books.first().cloned().unwrap_or_default();
    let info = book.child("BoQInfo");
    let totals = if books.len() == 1 {
        info.child("Totals").or(&book.child("Totals"))
    } else {
        award.child("Totals")
    };
    let version = first([
        header.value("Version"),
        ns.rsplit('/')
            .next()
            .filter(|v| v.starts_with("3."))
            .unwrap_or("")
            .into(),
    ]);
    if !version.is_empty() {
        doc.format.push(' ');
        doc.format.push_str(&version);
    }
    let shares = body.all("InvoiceShare");
    let share = |kind: &str, key: &str| {
        shares
            .iter()
            .find(|s| s.value("InvoiceShareType") == kind)
            .map(|s| s.value(key))
            .unwrap_or_default()
    };
    doc.title = first([
        award.value("OrdDescr ProjDescr"),
        info.value("LblBoQ Name"),
        book.value("RefBoQName"),
    ]);
    doc.project = project.value("LblPrj NamePrj PrjName RefPrjName");
    doc.date = first([
        invoice.value("InvoiceDate"),
        info.value("Date"),
        header.value("Date"),
    ]);
    doc.reference = first([
        invoice.value("InvoiceNo"),
        award.value("ContrNo OfferNo InquiryNo OrderConfNo"),
    ]);
    doc.currency = first([
        award.value("Cur"),
        project.value("Cur"),
        invoice.value("Cur"),
    ]);
    doc.net = first([totals.value(NET), share("basic amount", "Total")]);
    doc.vat = first([totals.value("VAT"), share("VAT", "Percent")]);
    doc.gross = first([totals.value("TotalGross"), body.value("TotalGross")]);
    doc.dates = [
        ("Angebotsfrist", award.value("BidDate")),
        ("Baubeginn", award.value("CnstStart")),
        ("Bauende", award.value("CnstEnd")),
        ("Liefertermin", award.value("DeliveryDate")),
        (
            "Leistungsbeginn",
            invoice.value("ServiceProvisionStartDate"),
        ),
        ("Leistungsende", invoice.value("ServiceProvisionEndDate")),
    ]
    .into_iter()
    .filter(|(_, v)| !v.is_empty())
    .collect();
    for parent in [&root, &project, &body] {
        doc.rows.extend(
            parent
                .children()
                .filter(|c| matches!(c.tag().as_str(), "AddText" | "Descrip"))
                .map(|c| c.note()),
        )
    }
    for el in root.all("Address") {
        let key = el.0.as_ref()?.parent_element()?.local_name();
        doc.party(role(&key), |keys| el.value(keys));
    }
    if books.is_empty() {
        body.collect(&mut doc, "", 0)?
    }
    for b in &books {
        if books.len() > 1 {
            doc.rows.push(Row {
                kind: Kind::Group,
                title: b.child("BoQInfo").value("LblBoQ Name"),
                ..Row::default()
            });
        }
        b.collect(&mut doc, "", 0)?;
    }
    (!doc.rows.is_empty()
        || !doc.parties.is_empty()
        || !doc.title.is_empty()
        || !doc.project.is_empty()
        || !doc.reference.is_empty())
    .then_some(doc)
}
