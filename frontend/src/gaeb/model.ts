// Read-only projection shared by GAEB 90, GAEB 2000 and GAEB DA XML.
// Keep absent quantities and prices distinct from explicit zeroes.
export type Party = {
  role: string;
  names: string[];
  address: string[];
  phone?: string;
  email?: string;
};

export type Entry = {
  kind: "group" | "item" | "note";
  oz: string;
  title: string;
  description?: string | Element;
  costs?: { name: string; qty: string; unit: string; value: string }[];
  qty?: string;
  unit?: string;
  price?: string;
  basis?: string;
  amount?: string;
  provisional?: boolean;
};

export type GaebDocument = {
  format: string;
  phase: string;
  title: string;
  project: string;
  date?: string;
  dates?: [string, string][];
  reference?: string;
  currency: string;
  net?: string;
  vat?: string;
  gross?: string;
  parties: Party[];
  entries: Entry[];
};

export const phases: Record<string, string> = {
  "31": "Aufmaß",
  "52": "Kalkulationsansätze",
  "80": "Leistungskatalog",
  "81": "Leistungsbeschreibung",
  "82": "Kostenanschlag",
  "83": "Angebotsaufforderung",
  "84": "Angebot",
  "85": "Nebenangebot",
  "86": "Auftragserteilung",
  "87": "Auftragsbestätigung",
  "89": "Rechnung",
  "93": "Preisanfrage",
  "94": "Preisangebot",
  "96": "Bestellung",
  "97": "Lieferantenbestätigung",
};

export function invalid(): never {
  throw new Error("invalid-gaeb");
}

export function phaseOf(value: string) {
  return Object.hasOwn(phases, value) ? value : invalid();
}

export function addParty(
  doc: GaebDocument,
  role: string,
  field: (...keys: string[]) => string,
) {
  const names = [
    field("Name1", "Name", "Firma"),
    field("Name2"),
    field("Name3"),
    field("Name4"),
  ].filter(Boolean);
  const city = [field("PCode", "PLZ"), field("City", "Ort")]
    .filter(Boolean)
    .join(" ");
  const address = [
    field("Contact", "Kontakt", "Ansprechpartner"),
    field("Street", "Strasse", "Straße", "Str"),
    city,
    field("Country", "Land"),
  ].filter(Boolean);
  const phone = field("Phone", "Telefon", "Tel");
  const email = field("Email", "E-Mail");
  if (names.length || address.length || phone || email)
    doc.parties.push({ role, names, address, phone, email });
}
