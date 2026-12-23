import { expect, test, type Page } from "@playwright/test";
import { readFile } from "node:fs/promises";
import { readGaeb } from "../src/gaeb/read";
import { hasGaebRoot, previewType } from "../src/file-preview-type";
import { bootstrapData, isTranscriptQuery } from "./fixtures/bootstrap-data";
import { installPushFixture } from "./fixtures/push-fixture";
import {
  agent,
  agents,
  config,
  project,
  transcript,
} from "./fixtures/visual-data";

function record(type: string, fields: Record<number, string>, index: number) {
  const line = Array(80).fill(" ");
  for (const [pos, value] of Object.entries({
    0: type,
    74: String(index).padStart(6, "0"),
    ...fields,
  }))
    line.splice(Number(pos), value.length, ...value);
  return line.join("");
}
function dFile(phase: string) {
  return Buffer.from(
    [
      record("00", { 10: phase, 12: "L", 62: "1122PPPPI", 71: "90" }, 1),
      record("01", { 2: "Gerüstbau" }, 2),
      record("02", { 2: "Sanierung der Schule" }, 3),
      record("03", { 2: "Stadt Musterhausen" }, 4),
      record("04", { 2: "Müller GmbH" }, 5),
      record("08", { 2: "EURO" }, 6),
      record("11", { 2: "01" }, 7),
      record("12", { 2: "Außenarbeiten" }, 8),
      record("11", { 2: "0102" }, 9),
      record("12", { 2: "Gerüst" }, 10),
      record(
        "21",
        { 2: "01020010A", 11: "NNN", 23: "00000012500", 34: "m²" },
        11,
      ),
      ...(phase === "82"
        ? [
            record(
              "23",
              { 2: "01020010A", 12: "00000012340", 24: "000000015425" },
              12,
            ),
          ]
        : []),
      record("25", { 2: "Wände einrüsten" }, 13),
      record("26", { 5: "Anschlüsse schützen." }, 14),
      record("99", {}, 15),
    ].join("\r\n"),
    "latin1",
  );
}

test("D86 permits a T0 preamble and an empty tenth-of-cent field", () => {
  const lines = [
    record("T0", {}, 1),
    record("70", { 2: "Export" }, 2),
    record("T1", { 2: "Hinweis" }, 3),
    record("T9", {}, 4),
    record("00", { 10: "86L", 62: "1122PPP0090" }, 5),
    record("21", { 2: "0202001", 23: "00000950000", 34: "m\xfc" }, 6),
    record("23", { 2: "0202001", 12: "0000000900", 24: "000000855000" }, 7),
    record("25", { 2: "Aushub" }, 8),
    record("26", { 5: "Aushub f\x81r Baugrube" }, 9),
    record("99", { 2: "000000855000", 21: "1900", 25: "000001017450" }, 10),
  ];
  const parse = (rows: string[]) =>
    readGaeb(Buffer.from(rows.join("\r\n"), "latin1"));
  expect(previewType("Beispiel.D86")).toBe("gaeb");
  expect(parse(lines)).toMatchObject({
    phase: "86",
    net: "0000008550.00",
    vat: "19.00",
    gross: "0000010174.50",
    entries: [
      {
        oz: "02.02.001",
        title: "Aushub",
        description: "Aushub für Baugrube",
        unit: "m³",
        price: "00000009.00",
        amount: "0000008550.00",
      },
    ],
  });
  expect(() => parse(lines.filter((row) => !row.startsWith("T9")))).toThrow();
  expect(() => parse(["70bad", ...lines.slice(4)])).toThrow();
  expect(() => parse([lines[0], "70bad", ...lines.slice(2)])).toThrow();
});

function pFile(phase: string) {
  return Buffer.from(`#begin[GAEB]1
    #begin[PrjInfo]2[Bez]Schulhof[end]#end[PrjInfo]
    #begin[Vergabe]3[DP]${phase}[end]
    #begin[AG]#begin[Adresse][Name1]Schulamt[end][Strasse]Talweg 7[end][PLZ]01234[end][Ort]Musterstadt[end]#end[Adresse]#end[AG]
    #begin[LV]#begin[LVInfo][Bez]Außenanlagen[end]
    #begin[LVGlied][Typ]LVStufe[end][Laenge]2[end]#end[LVGlied]
    #begin[LVGlied][Typ]Position[end][Laenge]4[end]#end[LVGlied]#end[LVInfo]
    #begin[LVBereich][OZ]01[end][Bez]Garten[end]
    #begin[Position][OZ]010010[end][Menge]3,5[end][ME]m[end]
    #begin[Beschreibung][Kurztext]{\\rtf1\\ansi Z\\'e4une}[end]
    [Langtext]{\\rtf1\\ansi Abbauen.\\par Entsorgen.}[end]#end[Beschreibung]
    #end[Position]#end[LVBereich]#end[LV]#end[Vergabe]#end[GAEB]9|15`);
}
for (const phase of ["81", "82", "83"]) {
  test(
    "GAEB 90 and 2000 retain addresses, nested item numbers, and text in DA " +
      phase,
    () => {
      for (const prefix of ["D", "P", "X"])
        expect(previewType("a." + prefix + phase, "text/plain")).toBe("gaeb");
      const d = readGaeb(dFile(phase));
      expect(d.phase).toBe(phase);
      expect(d.parties[1].names).toEqual(["Müller GmbH"]);
      expect(d.entries[2]).toMatchObject({
        oz: "01.02.0010A",
        title: "Wände einrüsten",
        qty: "00000012.500",
        unit: "m²",
        description: "Anschlüsse schützen.",
      });
      if (phase === "82")
        expect(d.entries[2]).toMatchObject({
          price: "00000012.340",
          amount: "0000000154.25",
        });
      else expect(d.entries[2].price).toBeUndefined();
      const p = readGaeb(pFile(phase));
      expect(p.phase).toBe(phase);
      expect(p.parties[0].address).toEqual(["Talweg 7", "01234 Musterstadt"]);
      expect(p.entries[1]).toMatchObject({
        oz: "01.0010",
        title: "Zäune",
        description: "Abbauen.\nEntsorgen.",
      });
    },
  );
}

const xml = `<?xml version="1.0" encoding="UTF-8"?>
<GAEB xmlns="http://www.gaeb.de/GAEB_DA_XML/DA82/3.3">
 <GAEBInfo><Version>3.3</Version><Date>2026-03-08</Date></GAEBInfo>
 <PrjInfo><NamePrj>Schulsanierung</NamePrj></PrjInfo><Award><DP>82</DP><AwardInfo><Cur>EUR</Cur></AwardInfo>
 <OWN><Address><Name1>Stadt Musterhausen</Name1><Street>Talweg 7</Street><PCode>01234</PCode><City>Musterstadt</City><Email>amt@example.test</Email></Address></OWN>
 <CTR><Address><Name1>Müller GmbH</Name1><Phone>030 012345</Phone></Address></CTR>
 <CnstSite><Address><Name1>Grundschule</Name1><Street>Parkweg 1</Street></Address></CnstSite>
 <BoQ><BoQInfo><LblBoQ>Innenausbau</LblBoQ><Totals><Total>154.25</Total></Totals></BoQInfo><BoQBody>
 <BoQCtgy RNoPart="01"><LblTx><p>Putzarbeiten</p></LblTx><BoQBody><Itemlist>
 <Item RNoPart="0010" RNoIndex="A"><Qty>12.500</Qty><QU>m²</QU><UP>12.340</UP><IT>154.25</IT>
 <Description><CompleteText><OutlineText><OutlTxt><p>Wände verputzen</p></OutlTxt></OutlineText>
 <DetailTxt><Text><p><span style="font-weight:bold">Fugen abdecken.</span></p><script>window.bad = true</script><img src="https://example.test/a" onerror="alert(1)"/><image Type="image/svg+xml" Encoding="base64">AAAA</image></Text></DetailTxt>
 </CompleteText></Description></Item>
 <Item RNoPart="0020"><Qty>0</Qty><QU>m</QU><Description><OutlineText><OutlTxt>Leisten</OutlTxt></OutlineText><DetailTxt><Text><p>Kanten brechen.</p></Text></DetailTxt></Description></Item>
 </Itemlist></BoQBody></BoQCtgy></BoQBody></BoQ></Award></GAEB>`;

test("generic XML requires a GAEB root", () => {
  expect(hasGaebRoot(xml)).toBe(true);
  expect(hasGaebRoot('<!-- source --><g:GAEB xmlns:g="urn:example"/>')).toBe(
    true,
  );
  expect(hasGaebRoot("<!-- <GAEB> --><config><GAEB/></config>")).toBe(false);
  expect(previewType("settings.xml")).toBe("code");
  expect(previewType("export.xml", "application/vnd.gaeb+xml")).toBe("gaeb");
});

async function openProject(page: Page) {
  const resolve = (query: string) => {
    if (query.includes("status{"))
      return { status: { authenticated: true, needsSetup: false } };
    if (isTranscriptQuery(query))
      return bootstrapData(query, {
        ...transcript,
        messages: [
          {
            ...transcript.messages[0],
            id: "gaeb-files",
            role: "assistant",
            wire: "",
            content: "[LV](ausschreibung/Schule.X82)",
            attachments: [
              {
                id: "offer",
                agentId: agent.id,
                projectId: project.id,
                name: "Angebot.P83",
                mimeType: "application/octet-stream",
                size: pFile("83").length,
                path: "",
                machineId: "",
              },
            ],
          },
        ],
      });
    if (query.includes("agents(projectId:")) return { project, agents };
    return config;
  };
  await installPushFixture(page, resolve);
  await page.route("**/graphql", (r) =>
    r.fulfill({ json: { data: resolve(r.request().postDataJSON().query) } }),
  );
  await page.goto(`/#/projects/${project.id}?agent=${agent.id}`);
}

test("GAEB XML renders project files as read-only bills with safe rich text and original downloads", async ({
  page,
}) => {
  await page.emulateMedia({ colorScheme: "light" });
  const requests: string[] = [];
  await page.route("**/workspace-file/**", (r) => {
    const params = new URL(r.request().url()).searchParams;
    expect(params.get("path")).toBe("ausschreibung/Schule.X82");
    requests.push(params.get("preview") ?? "download");
    return r.fulfill({ body: xml });
  });
  const external: string[] = [];
  await page.route("https://example.test/**", (r) => {
    external.push(r.request().url());
    return r.abort();
  });
  await openProject(page);
  await page.getByRole("link", { name: "LV", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Schule.X82" });
  await expect(
    dialog.getByRole("heading", { name: "Innenausbau" }),
  ).toBeVisible();
  for (const text of [
    "Kostenanschlag",
    "Schulsanierung",
    "Talweg 7",
    "01234 Musterstadt",
    "amt@example.test",
    "030 012345",
    "Parkweg 1",
    "01.0010A",
    "12,5 m²",
    "12,34 €",
    "154,25 €",
    "0 m",
  ])
    await expect(dialog).toContainText(text);
  await expect(dialog.locator("address")).toHaveCount(3);
  const bill = dialog.getByRole("table", { name: "Leistungsverzeichnis" });
  await expect(bill.getByRole("columnheader")).toHaveText([
    "OZ",
    "Bezeichnung",
    "Menge",
    "Einheitspreis",
    "Gesamt",
  ]);
  const position = bill.getByRole("button", { name: "Wände verputzen" });
  const details = bill.getByText("Fugen abdecken.", { exact: true });
  await expect(position).toHaveAttribute("aria-expanded", "false");
  await expect(details).toHaveCount(0);
  await position.click();
  await expect(position).toHaveAttribute("aria-expanded", "true");
  await expect(details).toHaveCSS("font-weight", "700");
  await expect(bill.getByText("Kanten brechen.")).toHaveCount(0);
  await expect(
    dialog.locator("textarea,[contenteditable=true],img,script,iframe"),
  ).toHaveCount(0);
  expect(external).toEqual([]);
  await dialog
    .getByRole("button", { name: "Alle Langtexte einblenden" })
    .click();
  await expect(bill.getByText("Kanten brechen.")).toBeVisible();
  await dialog
    .getByRole("button", { name: "Alle Langtexte ausblenden" })
    .click();
  await expect(details).toHaveCount(0);
  const search = dialog.getByRole("button", { name: "Positionen suchen" });
  await search.click();
  const input = dialog.getByRole("searchbox");
  await expect(input).toBeFocused();
  await input.fill("Fugen");
  await expect(dialog.getByText("Leisten")).toHaveCount(0);
  await expect(dialog.getByText("Putzarbeiten")).toBeVisible();
  await expect(details).toBeVisible();
  await input.press("Escape");
  await expect(search).toBeFocused();
  await expect(details).toHaveCount(0);
  await expect(bill.getByText("Leisten")).toBeVisible();
  const saving = page.waitForEvent("download");
  await dialog.getByRole("button", { name: "Herunterladen" }).click();
  expect(await readFile(await (await saving).path(), "utf8")).toBe(xml);
  expect(requests).toEqual(["gaeb", "download"]);
});

test("price-only offers keep the currency and amount together on small screens", async ({
  page,
}) => {
  await page.setViewportSize({ width: 320, height: 800 });
  await openProject(page);
  const offer = `<GAEB><Award><DP>84</DP><AwardInfo><Cur>EUR</Cur></AwardInfo>
    <BoQ><BoQInfo><Name>Innenausbau</Name></BoQInfo><BoQBody><Itemlist>
    <Item RNoPart="01.1"><Qty>180.676</Qty><UP>72.717</UP><IT>13138.22</IT></Item>
    </Itemlist></BoQBody></BoQ></Award></GAEB>`;
  await page.locator('input[type="file"]').setInputFiles({
    name: "Preise.x84",
    mimeType: "application/xml",
    buffer: Buffer.from(offer),
  });
  await page.getByRole("button", { name: "Preise.x84", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Preise.x84" });
  const table = dialog.getByRole("table", { name: "Leistungsverzeichnis" });
  await expect(table.getByRole("columnheader")).toHaveText([
    "OZ",
    "Menge",
    "EP",
    "Gesamt",
  ]);
  const total = table.getByRole("cell", { name: "13.138,22 €" });
  await expect(total).toBeVisible();
  expect(
    await total.evaluate((cell) => {
      const text = document.createRange();
      text.selectNodeContents(cell);
      return text.getClientRects().length;
    }),
  ).toBe(1);
  expect(await dialog.evaluate((el) => el.scrollWidth)).toBe(320);
});

test("mobile attachment, draft and invalid GAEB file keep their respective download actions", async ({
  page,
}) => {
  await page.setViewportSize({ width: 360, height: 800 });
  const requests: string[] = [];
  await page.route("**/attachments/**", (r) => {
    requests.push(r.request().url());
    return r.fulfill({ body: pFile("83") });
  });
  await openProject(page);
  await page.getByRole("button", { name: "Angebot.P83", exact: true }).click();
  const p = page.getByRole("dialog", { name: "Angebot.P83" });
  await expect(p).toContainText("Zäune");
  await expect(p).toContainText("01234 Musterstadt");
  await expect(p.getByRole("link", { name: "Herunterladen" })).toHaveAttribute(
    "download",
    "Angebot.P83",
  );
  await page.keyboard.press("Escape");
  await expect(p).toHaveCount(0);
  await page.locator('input[type="file"]').setInputFiles([
    { name: "Lokal.d82", mimeType: "", buffer: dFile("82") },
    {
      name: "Defekt.x83",
      mimeType: "application/xml",
      buffer: Buffer.from(
        xml.replace("<GAEB ", '<!DOCTYPE GAEB [<!ENTITY x "ignored">]><GAEB '),
      ),
    },
  ]);
  await page.getByRole("button", { name: "Lokal.d82", exact: true }).click();
  const d = page.getByRole("dialog", { name: "Lokal.d82" });
  await expect(d).toContainText("Wände einrüsten");
  await expect(d).toContainText("12,5 m² × 12,34 €");
  await expect(d).toContainText("154,25 €");
  await expect(d.getByText("Anschlüsse schützen.")).toBeVisible();
  await d.getByRole("button", { name: "Wände einrüsten" }).click();
  await expect(d.getByText("Anschlüsse schützen.")).toHaveCount(0);
  expect(await d.evaluate((el) => el.scrollWidth)).toBe(360);
  await page.keyboard.press("Escape");
  await expect(d).toHaveCount(0);
  await page.getByRole("button", { name: "Defekt.x83", exact: true }).click();
  const invalid = page.getByRole("dialog", { name: "Defekt.x83" });
  await expect(invalid.getByRole("alert")).toContainText("GAEB-Datei");
  await expect(
    invalid.getByRole("link", { name: "Herunterladen" }),
  ).toHaveAttribute("download", "Defekt.x83");
  expect(requests).toHaveLength(1);
});
