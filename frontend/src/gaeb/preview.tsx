import { useMemo, useRef, useState } from "react";
import { MoreButton, useBatch } from "../batches";
import { FullscreenDialogAction } from "../fullscreen-dialog";
import { Icon } from "../icons";
import { useMediaQuery } from "../media";
import { useI18n } from "../preferences";
import { phases, type Entry, type GaebDocument, type Party } from "./model";
import { RichText } from "./rich-text";

export { readGaeb } from "./read";

type Formatter = (value: string | undefined, money?: boolean) => string;

function formatter(locale: string, currency: string): Formatter {
  const code = currency === "EURO" ? "EUR" : currency;
  const unit = code === "EUR" ? "€" : code;
  const group = new Intl.NumberFormat(locale);
  const decimal = locale === "de-DE" ? "," : ".";
  // Retain every supplied decimal place of precision, even for large totals.
  return (value, money = false) => {
    if (!value) return "";
    const parts = /^([+-]?)(\d+)(?:[,.](\d+))?$/.exec(value);
    if (!parts || value.length > 48) return value;
    const fraction = (parts[3] ?? "")
      .replace(/0+$/, "")
      .padEnd(money ? 2 : 0, "0");
    return (
      parts[1] +
      group.format(BigInt(parts[2])) +
      (fraction ? decimal + fraction : "") +
      (money && unit ? "\u00a0" + unit : "")
    );
  };
}

function Address({ party }: { party: Party }) {
  const { t } = useI18n();
  return (
    <div className="min-w-0">
      <h3 className="mb-1 text-xs text-muted">{t(party.role)}</h3>
      <address className="text-sm leading-5 not-italic">
        {party.names.map((name, i) => (
          <div className="first:font-medium" key={i}>
            {name}
          </div>
        ))}
        {party.address.map((line, i) => (
          <span key={i} className="md:block">
            {i > 0 && <span className="md:hidden">, </span>}
            {line}
          </span>
        ))}
        {party.phone && <div>{party.phone}</div>}
        {party.email && <div>{party.email}</div>}
      </address>
    </div>
  );
}

function formatDate(value: string | undefined, locale: string) {
  if (!value || !/^\d{4}-\d\d-\d\d$/.test(value)) return value;
  const date = new Date(value + "T12:00:00Z");
  return !Number.isNaN(date.getTime())
    ? date.toLocaleDateString(locale, {
        day: "2-digit",
        month: "2-digit",
        year: "numeric",
        timeZone: "UTC",
      })
    : value;
}

function Summary({ doc, format }: { doc: GaebDocument; format: Formatter }) {
  const { t, numberLocale } = useI18n();
  const phase = t(phases[doc.phase]);
  const title = doc.title || doc.project;
  const subtitle = [
    doc.project !== title && doc.project,
    title && phase,
    doc.reference,
    formatDate(doc.date, numberLocale),
  ]
    .filter(Boolean)
    .join(" · ");
  const showNet = doc.net && !["81", "83", "93"].includes(doc.phase);
  const totalClass =
    showNet && doc.gross
      ? "flex justify-between gap-x-3 max-sm:items-baseline sm:flex-col-reverse"
      : "flex flex-col-reverse";
  return (
    <header className="space-y-6">
      <div className="flex flex-wrap items-start justify-between gap-x-6 gap-y-3">
        <div className="min-w-0 flex-[1_1_9rem]">
          <h2 className="text-lg font-medium">{title || phase}</h2>
          {subtitle && <p className="text-sm text-muted">{subtitle}</p>}
        </div>
        {(showNet || doc.gross) && (
          <dl
            className={
              "flex flex-wrap gap-x-6 gap-y-1 tabular-nums " +
              (showNet && doc.gross
                ? "max-sm:basis-full max-sm:flex-col sm:text-right"
                : "text-right")
            }
          >
            {showNet && (
              <div className={totalClass}>
                <dt className="text-sm text-muted">
                  {t("Summe netto")}
                  {doc.vat && " · " + format(doc.vat) + " % " + t("MwSt.")}
                </dt>
                <dd className="text-lg font-medium">{format(doc.net, true)}</dd>
              </div>
            )}
            {doc.gross && (
              <div className={totalClass}>
                <dt className="text-sm text-muted">{t("Gesamt brutto")}</dt>
                <dd className="text-lg font-medium">
                  {format(doc.gross, true)}
                </dd>
              </div>
            )}
          </dl>
        )}
      </div>
      {doc.parties.length > 0 && (
        <div className="grid gap-x-6 gap-y-4 sm:grid-cols-2 md:grid-cols-3">
          {doc.parties.map((party, i) => (
            <Address key={i} party={party} />
          ))}
        </div>
      )}
      {!!doc.dates?.length && (
        <dl className="flex flex-wrap gap-x-6 gap-y-2 text-sm tabular-nums">
          {doc.dates.map(([label, date]) => (
            <div key={label} className="flex items-center gap-2">
              <dt className="text-muted">{t(label)}</dt>
              <dd>{formatDate(date, numberLocale)}</dd>
            </div>
          ))}
        </dl>
      )}
    </header>
  );
}

function canExpand(row: Entry) {
  return row.kind === "item" && !!row.title && !!row.description;
}

function searchEntries(entries: Entry[], query: string) {
  const key = query.trim().toLowerCase();
  const expanded = new Set<Entry>();
  if (!key) return { query, rows: entries, expanded };
  const selected = new Set<Entry>();
  const parents: Entry[] = [];
  const groups = new Set<Entry>();
  for (const entry of entries) {
    if (entry.kind !== "note") {
      while (parents.length && !entry.oz.startsWith(parents.at(-1)!.oz + "."))
        parents.pop();
      if (entry.kind === "group") parents.push(entry);
    }
    const description =
      typeof entry.description === "string"
        ? entry.description
        : entry.description?.textContent;
    const inDescription = description?.toLowerCase().includes(key);
    if (inDescription && canExpand(entry)) expanded.add(entry);
    const match =
      inDescription ||
      [entry.oz, entry.title, entry.unit].some((v) =>
        v?.toLowerCase().includes(key),
      );
    if (match && entry.kind === "group") groups.add(entry);
    if (match || parents.some((parent) => groups.has(parent))) {
      parents.forEach((parent) => selected.add(parent));
      selected.add(entry);
    }
  }
  return {
    query,
    rows: entries.filter((entry) => selected.has(entry)),
    expanded,
  };
}

function billLayout(entries: Entry[], narrow: boolean) {
  const items = entries.filter((row) => row.kind === "item");
  const scope = items.some(
    (row) =>
      row.title || row.description || row.provisional || row.costs?.length,
  );
  const price = items.some((row) => row.price);
  const amount = items.some((row) => row.amount);
  // Price-only offers also fit in a regular table on a phone.
  const compact = narrow && scope;
  const columns = compact
    ? 1
    : 2 + Number(scope) + Number(price) + Number(amount);
  return { scope, price, amount, compact, columns, items };
}

function Bill({ doc, format }: { doc: GaebDocument; format: Formatter }) {
  const { t, numberLocale } = useI18n();
  const narrow = useMediaQuery("(width < 48rem)");
  const layout = useMemo(() => billLayout(doc.entries, narrow), [doc, narrow]);
  const { scope, price, amount, compact, columns, items } = layout;
  const [open, setOpen] = useState(
    () => new Set(items.length === 1 ? items : []),
  );
  const [search, setSearch] = useState<ReturnType<typeof searchEntries>>();
  const searchButton = useRef<HTMLButtonElement>(null);
  const section = useRef<HTMLElement>(null);
  const toolbar = useRef<HTMLDivElement>(null);
  const rows = search?.rows ?? doc.entries;
  const expanded = search?.expanded ?? open;
  const batch = useBatch(rows, search?.query, 60);
  const positions = (
    search ? rows.filter((e) => e.kind === "item").length : items.length
  ).toLocaleString(numberLocale);
  const expandable = useMemo(() => rows.filter(canExpand), [rows]);
  const allOpen = expandable.every((row) => expanded.has(row));
  const listTitle = t(
    ["93", "94", "96", "97"].includes(doc.phase)
      ? "Positionen"
      : "Leistungsverzeichnis",
  );

  function setExpanded(next: Set<Entry>) {
    if (search) setSearch({ ...search, expanded: next });
    else setOpen(next);
  }
  function toggle(row: Entry) {
    const next = new Set(expanded);
    if (next.has(row)) next.delete(row);
    else next.add(row);
    setExpanded(next);
  }
  function find(query: string) {
    // When the toolbar is pinned, bring the first match into view.
    if (
      section.current &&
      toolbar.current &&
      section.current.getBoundingClientRect().top <
        toolbar.current.getBoundingClientRect().top
    )
      section.current.scrollIntoView({ block: "start" });
    setSearch(searchEntries(doc.entries, query));
  }
  function closeSearch() {
    setSearch(undefined);
    searchButton.current?.focus();
  }

  return (
    <section className="mt-5" ref={section}>
      <div
        ref={toolbar}
        className="sticky top-0 z-20 flex h-12 items-center gap-1 bg-background"
      >
        {!search ? (
          <h3 className="min-w-0 flex-1 truncate text-base font-medium">
            {listTitle}{" "}
            <span className="text-sm font-normal text-muted">
              ({positions})
            </span>
          </h3>
        ) : (
          <div className="flex min-w-0 flex-1 items-center gap-2 border-b border-transparent focus-within:border-accent">
            <Icon name="search" className="size-[18px] text-muted" />
            <input
              autoFocus
              type="search"
              value={search.query}
              onChange={(e) => find(e.currentTarget.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape") {
                  e.preventDefault();
                  e.stopPropagation();
                  closeSearch();
                }
              }}
              aria-label={t("Positionen suchen")}
              placeholder={t("Positionen suchen")}
              className="h-11 min-w-0 flex-1 bg-transparent text-base outline-none placeholder:text-muted sm:text-sm [&::-webkit-search-cancel-button]:hidden"
            />
            <span role="status" className="text-sm text-muted tabular-nums">
              {positions}
            </span>
          </div>
        )}
        {expandable.length > 1 && (
          <FullscreenDialogAction
            icon={allOpen ? "fold" : "unfold"}
            label={t(
              allOpen
                ? "Alle Langtexte ausblenden"
                : "Alle Langtexte einblenden",
            )}
            onPress={() => setExpanded(new Set(allOpen ? [] : expandable))}
          />
        )}
        {doc.entries.length > 0 && (
          <FullscreenDialogAction
            ref={searchButton}
            icon={!search ? "search" : "close"}
            label={t(!search ? "Positionen suchen" : "Suche schließen")}
            onPress={() =>
              search
                ? closeSearch()
                : setSearch({ query: "", rows: doc.entries, expanded: open })
            }
          />
        )}
      </div>
      {!rows.length ? (
        <p
          role="status"
          className="border-t border-border py-6 text-center text-sm text-muted"
        >
          {t(
            search?.query.trim()
              ? "Keine Treffer"
              : "Keine Positionen vorhanden.",
          )}
        </p>
      ) : (
        <div className="overflow-clip rounded-lg border border-border">
          <table
            aria-label={listTitle}
            className={
              "w-full table-fixed text-left text-sm tabular-nums " +
              (!scope ? "max-sm:text-xs" : "")
            }
          >
            {!compact && (
              <thead className="sticky top-12 z-10 bg-default">
                <tr className="[&>th]:border-b [&>th]:border-border [&>th]:px-2 [&>th]:py-2 [&>th]:font-medium sm:[&>th]:px-3">
                  <th scope="col" className={scope ? "w-28" : "max-sm:w-1/5"}>
                    {t("OZ")}
                  </th>
                  {scope && <th scope="col">{t("Bezeichnung")}</th>}
                  <th
                    scope="col"
                    className={
                      scope ? "w-28 text-right" : "text-right max-sm:w-1/4"
                    }
                  >
                    {t("Menge")}
                  </th>
                  {price && (
                    <th
                      scope="col"
                      className={scope ? "w-32 text-right" : "text-right"}
                    >
                      {narrow ? (
                        <abbr
                          className="no-underline"
                          title={t("Einheitspreis")}
                        >
                          {t("EP")}
                        </abbr>
                      ) : (
                        t("Einheitspreis")
                      )}
                    </th>
                  )}
                  {amount && (
                    <th
                      scope="col"
                      className={
                        scope ? "w-32 text-right" : "text-right max-sm:w-[31%]"
                      }
                    >
                      {t("Gesamt")}
                    </th>
                  )}
                </tr>
              </thead>
            )}
            {batch.items.map((row, i) => (
              <tbody key={i} className="border-b border-border last:border-b-0">
                {row.kind === "group" ? (
                  <tr>
                    <td
                      colSpan={columns}
                      className={
                        "bg-default/40 py-2.5 font-medium " +
                        (compact ? "px-3" : "px-2 sm:px-3")
                      }
                    >
                      <div className="flex items-baseline gap-2">
                        {row.oz && (
                          <span className="max-w-1/3 shrink-0 md:w-26">
                            {row.oz}
                          </span>
                        )}
                        <span>{row.title}</span>
                        {row.amount && !search?.query.trim() && (
                          <span className="ml-auto max-w-1/2 shrink-0 text-right">
                            {format(row.amount, true)}
                          </span>
                        )}
                      </div>
                    </td>
                  </tr>
                ) : row.kind === "note" ? (
                  <tr>
                    <td colSpan={columns} className="px-3 py-3 leading-6">
                      {row.title && <p className="font-medium">{row.title}</p>}
                      {row.description && (
                        <RichText content={row.description} />
                      )}
                    </td>
                  </tr>
                ) : (
                  <ItemRow
                    row={row}
                    format={format}
                    layout={layout}
                    open={expanded.has(row)}
                    toggle={() => toggle(row)}
                  />
                )}
              </tbody>
            ))}
          </table>
        </div>
      )}
      <MoreButton batch={batch} />
    </section>
  );
}

function ItemRow({
  row,
  format,
  layout,
  open,
  toggle,
}: {
  row: Entry;
  format: Formatter;
  layout: ReturnType<typeof billLayout>;
  open: boolean;
  toggle: () => void;
}) {
  const { t } = useI18n();
  const { compact, scope, price, amount, columns } = layout;
  const details = row.title && open ? row.description : undefined;
  const qty = [format(row.qty), row.unit].filter(Boolean).join(" ");
  const unitPrice =
    row.price &&
    format(row.price, true) +
      (row.basis && Number(row.basis) !== 1 ? " / " + format(row.basis) : "");
  const total = format(row.amount, true);
  const title = (
    <div className="min-w-0 flex-1">
      {canExpand(row) ? (
        <button
          type="button"
          aria-expanded={open}
          className="group -my-2.5 flex min-h-10 w-full cursor-pointer items-start justify-between gap-2 rounded-sm py-2.5 text-left text-pretty focus-visible:outline-2 focus-visible:outline-focus max-md:font-medium md:aria-expanded:font-medium"
          onClick={toggle}
        >
          {row.title}
          <Icon
            name="chevron"
            className="mt-0.5 size-4 text-muted group-aria-expanded:rotate-180"
          />
        </button>
      ) : (
        row.title || (row.description && <RichText content={row.description} />)
      )}
      {row.provisional && (
        <div className="text-xs text-muted">{t("Bedarfsposition")}</div>
      )}
    </div>
  );
  return (
    <>
      {compact ? (
        <tr>
          <td className="px-3 py-2.5">
            <div className="flex items-baseline gap-3">
              {row.oz && <span className="max-w-1/3 text-muted">{row.oz}</span>}
              {title}
            </div>
            {(qty || unitPrice || total) && (
              <div className="mt-1 flex flex-wrap items-baseline gap-x-1.5">
                <span className="text-muted">
                  {qty}
                  {unitPrice && (qty ? " × " : t("EP") + " ")}
                  {unitPrice}
                </span>
                {total && <span className="ml-auto font-medium">{total}</span>}
              </div>
            )}
          </td>
        </tr>
      ) : (
        <tr className="align-top has-[button:hover]:bg-default/30 [&>td]:px-2 [&>td]:py-2.5 sm:[&>td]:px-3">
          <td className="text-muted">{row.oz}</td>
          {scope && <td>{title}</td>}
          <td className="text-right">{qty}</td>
          {price && <td className="text-right">{unitPrice}</td>}
          {amount && <td className="text-right">{total}</td>}
        </tr>
      )}
      {(details || !!row.costs?.length) && (
        <tr>
          <td colSpan={columns} className="px-3 pb-3 leading-6 md:pl-31">
            <div className="max-w-prose">
              {details && <RichText content={details} />}
              {row.costs?.map((cost, index) => (
                <div
                  key={index}
                  className="mt-1 flex flex-wrap gap-x-3 text-muted"
                >
                  <span>{cost.name}</span>
                  <span>
                    {format(cost.qty)} {cost.unit}
                  </span>
                  <span>{format(cost.value, true)}</span>
                </div>
              ))}
            </div>
          </td>
        </tr>
      )}
    </>
  );
}

export function GaebPreview({
  document: doc,
  name,
}: {
  document: GaebDocument;
  name: string;
}) {
  const { t, numberLocale } = useI18n();
  const format = useMemo(
    () => formatter(numberLocale, doc.currency),
    [numberLocale, doc.currency],
  );
  const expected = /\.[dpx](\d\d)$/i.exec(name)?.[1];
  return (
    <article className="mx-auto max-w-5xl p-4 [overflow-wrap:anywhere] sm:p-8">
      {expected && expected !== doc.phase && (
        <p role="status" className="mb-4 text-sm text-warning">
          {t("Die Austauschphase weicht von der Dateiendung ab.")}
        </p>
      )}
      <Summary doc={doc} format={format} />
      <Bill doc={doc} format={format} />
      <footer className="mt-3 text-xs text-muted">
        {doc.format} · DA {doc.phase}
      </footer>
    </article>
  );
}
