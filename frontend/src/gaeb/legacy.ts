// Adapted from stuck-lehnert/sortsys, sortsys-gaeb/src/core/legacy.ts
// (916c90de73c3fc8438720a6af8b88246efc26206, AGPL-3.0-only).
// Zentrale, 2026-12-22: project directly into the viewer, including early
// exchange phases, addresses and notes. No conversion or write-back.
import {
  addParty,
  invalid as fail,
  phaseOf,
  type Entry,
  type GaebDocument,
} from "./model";

function fixed(input: string, scale: number) {
  const value = input.trim();
  if (!value) return undefined;
  if (!/^[+-]?\d+$/.test(value)) return fail();
  const digits = value.replace(/^[+-]/, "").padStart(scale + 1, "0");
  return (
    (value.startsWith("-") ? "-" : "") +
    digits.slice(0, -scale) +
    "." +
    digits.slice(-scale)
  );
}

export function gaeb90(text: string): GaebDocument {
  const lines = text
    .trimEnd()
    .replace(/\u001a+$/, "")
    .split(/\r\n|\n|\r/)
    .filter((line) => line.trim());
  if (lines.length > 250000) return fail();
  // GAEB 90 permits a preamble before the first exchange record. Validate
  // its framing and fixed-width records without treating it as LV content.
  let start = 0;
  if (lines[0]?.startsWith("T0")) {
    start = 1;
    while (/^(?:T1|7[0-9])/.test(lines[start] ?? "")) start++;
    if (!lines[start]?.startsWith("T9")) return fail();
    start++;
  }
  const header = lines[start];
  if (!header?.startsWith("00")) return fail();
  const phase = phaseOf(header.slice(10, 12));
  const mask = header.slice(62, 71).trim().replace(/0+$/, "");
  if (!/^1*2*3*4*P+I?$/.test(mask)) return fail();
  const levels = mask.match(/1+|2+|3+|4+|P+/g)!;
  const doc: GaebDocument = {
    format: "GAEB 90",
    phase,
    title: "",
    project: "",
    currency: "",
    parties: [],
    entries: [],
  };
  const positions = new Map<string, Entry>();
  let current: Entry | undefined;
  function number(raw: string, group: boolean) {
    const parts: string[] = [];
    let offset = 0;
    for (const level of levels) {
      parts.push(raw.slice(offset, offset + level.length).trim());
      offset += level.length;
    }
    if (group) while (parts.at(-1) === "") parts.pop();
    if (!parts.length || parts.some((p) => !/^[\da-z]+$/i.test(p)))
      return fail();
    return (
      parts.join(".") +
      (!group && mask.endsWith("I") ? raw.slice(offset).trim() : "")
    );
  }
  for (const [index, line] of lines.entries()) {
    if (
      line.length !== 80 ||
      !/^(?:\d{2}|T[019])/.test(line) ||
      !/^\d{6}$/.test(line.slice(74))
    )
      return fail();
    if (index < start) continue;
    const type = line.slice(0, 2);
    const raw = line.slice(2, 11);
    const label = line.slice(2, 72).trim();
    if (type === "01") {
      doc.title = line.slice(2, 42).trim();
      doc.date = line.slice(42, 72).match(/\d\d\.\d\d\.\d{2,4}/)?.[0];
    } else if (type === "02") doc.project = line.slice(2, 62).trim();
    else if ((type === "03" || type === "04") && label)
      doc.parties.push({
        role: type === "03" ? "Auftraggeber" : "Bieter / Auftragnehmer",
        names: [label],
        address: [],
      });
    else if (type === "08") doc.currency = line.slice(2, 6).trim();
    else if (type === "11" || type === "20" || type === "24") {
      const group = type === "11";
      current = {
        kind: group ? "group" : "note",
        oz: group ? number(raw, true) : "",
        title: "",
      };
      doc.entries.push(current);
    } else if (type === "21" || type === "22" || type === "23") {
      current = positions.get(raw);
      if (!current) {
        current = { kind: "item", oz: number(raw, false), title: "" };
        doc.entries.push(current);
        positions.set(raw, current);
      }
      if (type === "21") {
        current.qty = fixed(line.slice(23, 34), 3);
        current.unit = line.slice(34, 38).trim();
        current.provisional = /[EM]/.test(line[12]);
      } else {
        // EP stores cents in columns 13–22. Column 23 (EPZPF) is an
        // optional tenth of a cent. A space there must not shift the price.
        current.price = fixed(line.slice(12, 23), line[22] === " " ? 2 : 3);
        current.amount = fixed(line.slice(24, 36), 2);
      }
    } else if ((type === "12" || type === "25") && current) {
      current.title += (current.title ? " " : "") + label;
    } else if (type === "26" && current) {
      current.description =
        (current.description ? current.description + "\n" : "") +
        line.slice(5, 60).trimEnd();
    } else if (type === "31" || type === "33") current = undefined;
    else if (type === "99") {
      doc.net = fixed(line.slice(2, 14), 2);
      if (/^\d{4}\d{12}$/.test(line.slice(21, 37))) {
        doc.vat = fixed(line.slice(21, 25), 2);
        doc.gross = fixed(line.slice(25, 37), 2);
      }
    }
  }
  if (!doc.entries.length && !doc.title) return fail();
  return doc;
}

type ObjectNode = {
  name: string;
  values: Map<string, string>;
  children: ObjectNode[];
};
function objects(text: string): ObjectNode {
  const root: ObjectNode = { name: "root", values: new Map(), children: [] };
  const stack = [root];
  const token =
    /#(begin|end)\[([^\]\r\n]+)\](?:\d+(?:\|\d+)?)?|\[([^\]\r\n]+)\]([\s\S]*?)\[end\]/giy;
  let last = 0,
    count = 0;
  while (last < text.length) {
    if (/\s/.test(text[last])) {
      last++;
      continue;
    }
    token.lastIndex = last;
    const match = token.exec(text);
    if (!match || ++count > 250000) return fail();
    last = token.lastIndex;
    if (match[1]?.toLowerCase() === "begin") {
      if (stack.length >= 32) return fail();
      const next: ObjectNode = {
        name: match[2],
        values: new Map(),
        children: [],
      };
      stack.at(-1)!.children.push(next);
      stack.push(next);
    } else if (match[1]) {
      if (
        stack.length === 1 ||
        stack.pop()!.name.toLowerCase() !== match[2].toLowerCase()
      )
        return fail();
    } else stack.at(-1)!.values.set(match[3].toLowerCase(), match[4]);
  }
  if (stack.length !== 1) return fail();
  return root;
}
/** Bounded RTF text projection, excluding embedded objects and font tables. */
function rtf(input: string): string {
  if (!/^\s*\{\\rtf/.test(input)) return input.trim();
  let result = "",
    skip = false,
    fallback = 1,
    remaining = 0;
  const stack: Array<{ skip: boolean; fallback: number }> = [];
  const tokens =
    input.match(
      /\\'[0-9a-fA-F]{2}|\\[a-zA-Z]+-?\d* ?|\\[^a-zA-Z]|[{}]|[^\\{}]+/g,
    ) ?? [];
  if (tokens.length > 100000) return fail();
  for (const token of tokens) {
    if (token === "{") {
      if (stack.length >= 64) return fail();
      stack.push({ skip, fallback });
    } else if (token === "}") {
      const previous = stack.pop();
      if (previous) {
        skip = previous.skip;
        fallback = previous.fallback;
      }
    } else if (token.startsWith("\\")) {
      const cmd = /^\\([a-zA-Z]+)(-?\d+)?/.exec(token);
      if (cmd) {
        const name = cmd[1].toLowerCase();
        if (
          [
            "fonttbl",
            "colortbl",
            "stylesheet",
            "info",
            "pict",
            "object",
            "fldinst",
          ].includes(name)
        )
          skip = true;
        if (skip) continue;
        if (name === "uc")
          fallback = Math.max(0, Math.min(16, Number(cmd[2] ?? 1)));
        else if (name === "u") {
          result += String.fromCharCode((Number(cmd[2]) + 65536) % 65536);
          remaining = fallback;
        } else if (["par", "line"].includes(name)) result += "\n";
        else if (name === "tab") result += "\t";
      } else if (!skip) {
        const char =
          token[1] === "'"
            ? new TextDecoder("windows-1252").decode(
                Uint8Array.of(parseInt(token.slice(2), 16)),
              )
            : token[1] === "~"
              ? " "
              : token[1] === "_"
                ? "-"
                : /[\\{}]/.test(token[1])
                  ? token[1]
                  : "";
        if (token[1] === "*") {
          skip = true;
          continue;
        }
        if (remaining) remaining--;
        else result += char;
      }
    } else if (!skip) {
      const chunk = token.replace(/[\r\n]/g, "");
      result += chunk.slice(remaining);
      remaining = Math.max(0, remaining - chunk.length);
    }
  }
  return result.trim();
}

export function gaeb2000(text: string): GaebDocument {
  const root = objects(text);
  const child = (n: ObjectNode | undefined, name: string) =>
    n?.children.find((c) => c.name.toLowerCase() === name.toLowerCase());
  const value = (n: ObjectNode | undefined, ...keys: string[]) => {
    for (const key of keys) {
      const val = n?.values.get(key.toLowerCase())?.trim();
      if (val) return rtf(val);
    }
    return "";
  };
  const gaeb = child(root, "GAEB");
  const award = child(gaeb, "Vergabe");
  const lv = child(award, "LV");
  if (!gaeb || !award || !lv) return fail();
  const info = child(lv, "LVInfo");
  const project = child(gaeb, "PrjInfo");
  const doc: GaebDocument = {
    format: "GAEB 2000",
    phase: phaseOf(value(award, "DP")),
    title: value(info, "Bez", "Name"),
    project: value(project, "Bez", "Name"),
    currency:
      value(child(award, "VergabeInfo"), "Wae") || value(project, "Wae"),
    date: value(info, "Datum") || value(child(gaeb, "GAEBInfo"), "Datum"),
    net: value(child(info, "Summen"), "Gesamt", "Summe", "Netto"),
    parties: [],
    entries: [],
  };
  for (const [key, role] of [
    ["AG", "Auftraggeber"],
    ["AN", "Bieter / Auftragnehmer"],
    ["Baustelle", "Baustelle"],
    ["Planer", "Planer"],
  ]) {
    const party = child(award, key) ?? child(gaeb, key);
    addParty(doc, role, (...keys) =>
      value(child(party, "Adresse") ?? party, ...keys),
    );
  }
  const lengths =
    info?.children
      .filter(
        (c) =>
          c.name.toLowerCase() === "lvglied" && value(c, "Typ") !== "Index",
      )
      .map((c) => Number(value(c, "Laenge"))) ?? [];
  if (
    lengths.length > 10 ||
    lengths.some((n) => !Number.isInteger(n) || n < 1 || n > 14)
  )
    return fail();
  const visit = (container: ObjectNode, parents: string[]) => {
    if (parents.length > 10) return fail();
    for (const c of container.children) {
      const tag = c.name.toLowerCase();
      if (
        !["lvbereich", "position", "hinweis", "unterbeschreibung"].includes(tag)
      )
        continue;
      const group = tag === "lvbereich";
      const raw = value(c, "OZ");
      const offset = lengths
        .slice(0, parents.length)
        .reduce((a, b) => a + b, 0);
      const part =
        raw.length > offset && raw.startsWith(parents.join(""))
          ? raw.slice(offset)
          : raw;
      const path = part ? [...parents, part] : parents;
      const desc = child(c, "Beschreibung");
      doc.entries.push({
        kind: group ? "group" : tag === "position" ? "item" : "note",
        oz: raw ? path.join(".") : "",
        title: value(desc, "Kurztext") || value(c, "Bez", "Kurztext"),
        description: value(desc, "Langtext") || value(c, "Langtext"),
        qty: value(c, "Menge"),
        unit: value(c, "ME"),
        price: value(c, "EP"),
        amount: value(c, "GB"),
      });
      visit(c, path);
    }
  };
  visit(lv, []);
  if (!doc.entries.length && !doc.title) return fail();
  return doc;
}
