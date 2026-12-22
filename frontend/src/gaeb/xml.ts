// Read-only adaptation of Sortsys core/document.ts and canvas/gaebLayout.ts.
// See legacy.ts for upstream revision and licence. XML nodes stay in the
// detached parser document. The preview renders only permitted text and images.
import {
  addParty,
  invalid,
  phaseOf,
  type GaebDocument,
  type Entry,
} from "./model";

function child(parent: Element | undefined, ...names: string[]) {
  if (parent)
    for (const node of parent.children)
      if (
        node.namespaceURI === parent.namespaceURI &&
        names.includes(node.localName)
      )
        return node;
}
function all(parent: Element, name: string) {
  return Array.from(parent.getElementsByTagNameNS(parent.namespaceURI, name));
}
function text(node?: Element) {
  const result = node?.textContent?.trim() ?? "";
  return result === "…" ? "" : result;
}
function value(parent: Element | undefined, ...names: string[]) {
  for (const name of names) {
    const str = text(child(parent, name));
    if (str) return str;
  }
  return "";
}

const roles: Record<string, string> = {
  OWN: "Auftraggeber",
  CTR: "Bieter / Auftragnehmer",
  CnstSite: "Baustelle",
  InvoiceCreator: "Rechnungssteller",
  InvoiceRecipient: "Rechnungsempfänger",
  SupplierInfo: "Lieferant",
  CustomerInfo: "Kunde",
  PlannerInfo: "Planer",
  InvoiceInfo: "Rechnungsempfänger",
  DeliveryPlaceInfo: "Lieferanschrift",
  Planer: "Planer",
  Architect: "Architekt",
  DlvyAdr: "Lieferanschrift",
  Awarder: "Vergabestelle",
};

// REB 23.003 stores the label, factor, formula and reference in fixed fields.
// The expression is displayed as supplied and is never executed.
function takeoffText(element: Element) {
  const row = element.getAttribute("Row") ?? "";
  if (row[11] === "*") return row.slice(13, 69).trim();
  if (row.slice(29, 31) !== "91" || row.length < 75) return row.trim();
  const factor = row.slice(22, 29).trim();
  const expression = row.slice(31, 69).trim().replace(/=$/, "");
  return [
    row.slice(69, 75).trim(),
    row.slice(13, 22).trim(),
    factor && factor !== "1000"
      ? "(" + factor + " / 1000) × (" + expression + ")"
      : expression,
  ]
    .filter(Boolean)
    .join(" · ");
}

function net(totals?: Element) {
  return value(totals, "TotAfterDisc", "TotalNet", "Total");
}

function item(element: Element, oz: string): Entry {
  const description = child(element, "Description") ?? element;
  const outline =
    all(description, "OutlTxt")[0] ??
    child(description, "OutlineText", "LblTx");
  const detail =
    all(description, "DetailTxt")[0] ??
    child(description, "Text", "TextOutlTxt");
  const price = child(element, "UP", "NetPrice", "OfferPrice");
  const pending =
    price &&
    Array.from(price.childNodes).some(
      (node) =>
        node.nodeType === Node.COMMENT_NODE &&
        node.nodeValue === "sortsys:price-pending",
    );
  const takeoff = child(element, "QtyDeterm");
  const rows =
    takeoff &&
    all(takeoff, "QTakeoff").map(takeoffText).filter(Boolean).join("\n");
  const costs = all(element, "CostApproach").map((c) => ({
    name: c.getAttribute("Key") ?? "",
    qty: value(c, "CostApproachQty"),
    unit: value(c, "CostApproachQU"),
    value: value(c, "Value"),
  }));
  return {
    kind: "item",
    oz,
    title: text(outline) || value(element, "ArtNo", "ShortText"),
    description: detail ?? (rows || undefined),
    costs,
    qty: value(element, "BillQty", "Qty") || value(takeoff, "Qty"),
    unit: value(element, "QU"),
    price: pending ? "" : text(price),
    basis: value(element, "PriceBasis"),
    amount: pending ? "" : value(element, "IT"),
    provisional: !!value(element, "Provis"),
  };
}

function collect(
  doc: GaebDocument,
  parent: Element,
  parts: string[] = [],
  depth = 0,
) {
  if (depth > 48 || doc.entries.length > 100000) return invalid();
  for (const node of parent.children) {
    if (node.namespaceURI !== parent.namespaceURI) continue;
    const tag = node.localName;
    if (
      tag === "BoQCtgy" ||
      tag === "Item" ||
      tag === "MarkupItem" ||
      tag === "OrderItem"
    ) {
      const part =
        node.getAttribute("RNoPart")?.trim() || value(node, "OrderPosNo");
      const path = part ? [...parts, part] : parts;
      const oz = path.join(".") + (node.getAttribute("RNoIndex")?.trim() ?? "");
      if (tag === "BoQCtgy") {
        doc.entries.push({
          kind: "group",
          oz,
          title: value(node, "LblTx"),
          amount: net(child(node, "Totals")),
        });
        collect(doc, node, path, depth + 1);
      } else doc.entries.push(item(node, oz));
    } else if (
      tag === "Remark" ||
      tag === "PerfDescr" ||
      tag === "AddText" ||
      tag === "Preface" ||
      tag === "Note"
    ) {
      doc.entries.push({
        kind: "note",
        oz: "",
        title: value(node, "PerfLbl", "OutlineAddText"),
        description: child(node, "Description", "DetailAddText") ?? node,
      });
    } else if (
      ["BoQBody", "Itemlist", "ItemList", "OrderItems", "Lot"].includes(tag)
    ) {
      collect(doc, node, parts, depth + 1);
    }
  }
}

function parseXml(source: string) {
  if (/<!DOCTYPE\b|<!ENTITY\b/i.test(source)) return invalid();
  const xml = new DOMParser().parseFromString(source, "application/xml");
  if (
    xml.getElementsByTagName("parsererror").length ||
    xml.documentElement.localName !== "GAEB"
  )
    return invalid();
  return xml.documentElement;
}

export function gaebXml(source: string): GaebDocument {
  let root = parseXml(source);
  const namespace = root.namespaceURI ?? "";
  if (
    namespace &&
    !/^https?:\/\/(?:www\.)?gaeb\.de\/GAEB_DA_XML\//i.test(namespace)
  )
    return invalid();
  const nativePhase = /\/DA(\d+)\//.exec(namespace)?.[1];
  // Sortsys keeps the optional scope of editable DA84 offers in comments.
  if (
    nativePhase === "84" &&
    Array.from(root.childNodes).some(
      (n) => n.nodeType === 8 && n.nodeValue === "sortsys:editable-offer:v1",
    )
  ) {
    root = parseXml(
      source.replace(/<!\[CDATA\[[\s\S]*?\]\]>|<!--[\s\S]*?-->/g, (token) => {
        const prefix = "<!--sortsys:offer-field:v1:";
        if (!token.startsWith(prefix)) return token;
        const field = decodeURIComponent(token.slice(prefix.length, -3));
        return /^<(?:[\w.-]+:)?(?:QU|Description|LblTx|OWN)(?:[\s/>])/.test(
          field,
        )
          ? field
          : invalid();
      }),
    );
  }
  const body = child(root, "Award", "QtyDeterm", "Invoice", "Order");
  if (!body) return invalid();
  const headerPhase = value(body, "DP");
  if (headerPhase && nativePhase && nativePhase !== headerPhase)
    return invalid();
  const phase = phaseOf(headerPhase || nativePhase || "");
  const header = child(root, "GAEBInfo");
  const project = child(root, "PrjInfo") ?? child(body, "PrjInfo");
  const award = child(body, "AwardInfo", "QtyDetermInfo", "OrderInfo");
  const invoice = child(body, "InvoiceHeader");
  const books = all(body, "BoQ");
  const info = child(books[0], "BoQInfo");
  const totals =
    books.length === 1
      ? (child(info, "Totals") ?? child(books[0], "Totals"))
      : child(award, "Totals");
  const version =
    value(header, "Version") || /\/(3\.\d+)$/.exec(namespace)?.[1];
  const dates: [string, string][] = [
    ["Angebotsfrist", value(award, "BidDate")],
    ["Baubeginn", value(award, "CnstStart")],
    ["Bauende", value(award, "CnstEnd")],
    ["Liefertermin", value(award, "DeliveryDate")],
    ["Leistungsbeginn", value(invoice, "ServiceProvisionStartDate")],
    ["Leistungsende", value(invoice, "ServiceProvisionEndDate")],
  ];
  const shares = invoice ? all(body, "InvoiceShare") : [];
  const share = (type: string) =>
    shares.find((s) => value(s, "InvoiceShareType") === type);
  const doc: GaebDocument = {
    phase,
    format: ["GAEB DA XML", version].filter(Boolean).join(" "),
    title:
      value(award, "OrdDescr", "ProjDescr") ||
      value(info, "LblBoQ", "Name") ||
      value(books[0], "RefBoQName"),
    project: value(project, "LblPrj", "NamePrj", "PrjName", "RefPrjName"),
    dates: dates.filter(([, date]) => date),
    date:
      value(invoice, "InvoiceDate") ||
      value(info, "Date") ||
      value(header, "Date"),
    reference:
      value(invoice, "InvoiceNo") ||
      value(award, "ContrNo", "OfferNo", "InquiryNo", "OrderConfNo"),
    currency:
      value(award, "Cur") || value(project, "Cur") || value(invoice, "Cur"),
    net: net(totals) || value(share("basic amount"), "Total"),
    vat: value(totals, "VAT") || value(share("VAT"), "Percent"),
    gross: value(totals, "TotalGross") || value(body, "TotalGross"),
    entries: [],
    parties: [],
  };
  for (const parent of [root, project, body]) {
    if (!parent) continue;
    for (const note of parent.children) {
      if (note.localName === "AddText" || note.localName === "Descrip")
        doc.entries.push({
          kind: "note",
          oz: "",
          title: value(note, "OutlineAddText"),
          description: child(note, "DetailAddText") ?? note,
        });
    }
  }
  for (const address of all(root, "Address")) {
    const key = address.parentElement!.localName;
    const role = Object.hasOwn(roles, key) ? roles[key] : "Anschrift";
    addParty(doc, role, (...keys) => value(address, ...keys));
  }
  if (books.length) {
    for (const book of books) {
      if (books.length > 1)
        doc.entries.push({
          kind: "group",
          oz: "",
          title: value(child(book, "BoQInfo"), "LblBoQ", "Name"),
        });
      collect(doc, book);
    }
  } else collect(doc, body);
  if (
    !doc.entries.length &&
    !doc.title &&
    !doc.project &&
    !doc.parties.length &&
    !doc.reference
  )
    return invalid();
  return doc;
}
