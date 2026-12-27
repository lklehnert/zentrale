use super::*;
use roxmltree::{Document, Node, ParsingOptions};

#[derive(Clone, Copy, Default)]
struct Xml<'a, 'input>(Option<Node<'a, 'input>>);

impl<'a, 'input> Xml<'a, 'input> {
    fn root(document: &'a Document<'input>) -> Option<Self> {
        let root = document.root_element();
        let tag = root.tag_name();
        if tag.name() != "GAEB" {
            return None;
        }
        if let Some(ns) = tag.namespace() {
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
        self.0.into_iter().flat_map(|node| {
            let ns = node.tag_name().namespace();
            node.children()
                .filter(move |n| n.is_element() && n.tag_name().namespace() == ns)
                .map(|n| Self(Some(n)))
        })
    }
    fn tag(&self) -> &'input str {
        self.0.map_or("", |n| n.tag_name().name())
    }
    fn child(&self, names: &str) -> Self {
        self.children()
            .find(|c| names.split_whitespace().any(|name| name == c.tag()))
            .unwrap_or_default()
    }
    fn all(&self, name: &str) -> Vec<Self> {
        let Some(node) = self.0 else { return vec![] };
        node.descendants()
            .skip(1)
            .filter(|n| {
                n.is_element()
                    && n.tag_name().name() == name
                    && n.tag_name().namespace() == node.tag_name().namespace()
            })
            .map(|n| Self(Some(n)))
            .collect()
    }
    fn text(&self) -> String {
        let text: String = self
            .0
            .into_iter()
            .flat_map(|node| node.descendants())
            .filter(Node::is_text)
            .filter_map(|node| node.text())
            .collect();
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
            .and_then(|n| n.attribute(name))
            .unwrap_or_default()
            .into()
    }
    fn or(&self, other: &Self) -> Self {
        if self.0.is_some() { *self } else { *other }
    }
    fn comment(&self, marker: &str) -> bool {
        self.0.is_some_and(|node| {
            node.children()
                .any(|part| part.is_comment() && part.text() == Some(marker))
        })
    }
    fn description(&self) -> (Self, Self) {
        let desc = self.child("Description DetailAddText").or(self);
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
        (outline, detail)
    }

    fn rendered(&self) -> Vec<rich::Part> {
        self.0.map(rich::collect).unwrap_or_default()
    }

    fn item(&self, oz: String) -> Row {
        let (outline, detail) = self.description();
        let price = self.child("UP NetPrice OfferPrice");
        let pending = price.comment("sortsys:price-pending");
        let qty = self.child("QtyDeterm");
        let rich = detail.rendered();
        let text = if detail.0.is_some() {
            rich::plain(&rich)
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
            title: first([
                rich::plain(&outline.rendered()),
                self.value("ArtNo ShortText"),
            ]),
            desc: text,
            rich,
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
        let (outline, detail) = self.description();
        let fallback = self.child("Description DetailAddText").or(self);
        let rich = detail.or(&fallback).rendered();
        Row {
            kind: Kind::Note,
            title: first([
                rich::plain(&outline.rendered()),
                self.value("PerfLbl OutlineAddText"),
            ]),
            desc: rich::plain(&rich),
            rich,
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
            match tag {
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
fn takeoff(el: &Xml<'_, '_>) -> String {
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
    join(&[&part(69, 75), &part(13, 22), &expr], ", ")
}

// Optional DA84 fields are percent-encoded comments in Sortsys offers.
// Skip CDATA as a unit and subject the expanded document to the same checks.
fn offer(mut source: &str) -> Option<String> {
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
            let field = unescape(data)?;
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
    Some(out)
}

fn unescape(source: &str) -> Option<String> {
    let mut bytes = source.bytes();
    let mut out = Vec::new();
    while let Some(byte) = bytes.next() {
        out.push(if byte == b'%' {
            let upper = char::from(bytes.next()?).to_digit(16)?;
            let lower = char::from(bytes.next()?).to_digit(16)?;
            (upper * 16 + lower) as u8
        } else {
            byte
        });
    }
    String::from_utf8(out).ok()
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

fn document(text: &str) -> Option<Document<'_>> {
    Document::parse_with_options(
        text,
        ParsingOptions {
            nodes_limit: 500_000,
            ..ParsingOptions::default()
        },
    )
    .ok()
}

fn phase_from_ns(ns: &str) -> Option<&str> {
    ns.split('/').find_map(|s| {
        s.strip_prefix("DA")
            .filter(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))
    })
}

pub(super) fn parse(text: &str) -> Option<Bill> {
    let parsed = document(text)?;
    let root = Xml::root(&parsed)?;
    let ns = root.0?.tag_name().namespace().unwrap_or_default();
    if phase_from_ns(ns) == Some("84") && root.comment("sortsys:editable-offer:v1") {
        let expanded = offer(text)?;
        return project(Xml::root(&document(&expanded)?)?, ns);
    }
    project(root, ns)
}

fn project(root: Xml<'_, '_>, ns: &str) -> Option<Bill> {
    let native = phase_from_ns(ns);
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
    let book = books.first().copied().unwrap_or_default();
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
                .filter(|c| matches!(c.tag(), "AddText" | "Descrip"))
                .map(|c| c.note()),
        )
    }
    for el in root.all("Address") {
        let key = el.0?.parent_element()?.tag_name().name();
        doc.party(role(key), |keys| el.value(keys));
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
