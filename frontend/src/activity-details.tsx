import { Chip } from "@heroui/react";
import { lazy, Suspense, useMemo, useState, type ReactNode } from "react";
import { toolLabel } from "./activity-labels";
import { MoreButton, useBatch } from "./batches";
import { CodeSnippet } from "./code-snippet";
import { MessageMarkdown } from "./message-markdown";
import { useI18n } from "./preferences";
import { useProjectPath } from "./project-path";
import { loadRust } from "./rust";

// The Rust transcript reader selects and filters all data. Keep the existing
// interactive code, Markdown, URL and scrolling widgets for this client.
type Parts = Part[];
type List = { label: string; page: number; items: Parts[] };
type Part =
  | { Text: string }
  | { Note: string }
  | { Mono: string }
  | { Path: string }
  | { Time: string }
  | { Number: string }
  | { Status: [string, "default" | "success" | "danger"] }
  | { Tool: string }
  | { Markdown: string }
  | { Link: [string, string] }
  | { Code: { text: string; label: string; style: string; line: number } }
  | { Fields: [string, Parts][] }
  | { List: List }
  | { File: [string, string, boolean] }
  | { Details: [string, string] }
  | { Group: [string, Parts] };

function Rows({ label, page, items }: List) {
  const batch = useBatch(items, label, page);
  return (
    <div>
      <ul aria-label={label || undefined} className="divide-y divide-border">
        {batch.items.map((row, i) => (
          <li className="min-w-0 space-y-1 py-2" key={i}>
            <PartsView parts={row} />
          </li>
        ))}
      </ul>
      <MoreButton batch={batch} />
    </div>
  );
}

function Details({ value: [label, content] }: { value: [string, string] }) {
  const [open, setOpen] = useState(false);
  return (
    <details onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary className="cursor-pointer py-1 text-xs text-muted">
        {label}
      </summary>
      {open && (
        <pre className="max-h-96 overflow-auto rounded-lg border border-border p-3 text-xs">
          {content}
        </pre>
      )}
    </details>
  );
}

function PartsView({ parts }: { parts: Parts }) {
  const { t, numberLocale } = useI18n();
  const path = useProjectPath();
  function render(p: Part): ReactNode {
    if ("Code" in p) {
      const { text, label, style, line } = p.Code;
      return (
        <CodeSnippet
          text={text}
          label={path(label)}
          wrap={style === "wrap"}
          highlightPatch={style === "patch"}
          formatJavaScript={style === "js"}
          startLine={line}
        />
      );
    }
    if ("Fields" in p)
      return (
        <dl className="flex min-w-0 flex-wrap items-baseline gap-x-6 gap-y-2">
          {p.Fields.map(([key, value], i) => (
            <div key={i} className="min-w-0 max-w-full">
              <dt className="text-xs font-medium leading-6 text-muted">
                {key}
              </dt>
              <dd className="min-w-0">
                <PartsView parts={value} />
              </dd>
            </div>
          ))}
        </dl>
      );
    if ("List" in p) return <Rows {...p.List} />;
    if ("Group" in p)
      return (
        <div aria-label={p.Group[0]} className="min-w-0 space-y-3">
          <PartsView parts={p.Group[1]} />
        </div>
      );
    if ("File" in p)
      return (
        <div className="flex items-start gap-3 text-xs leading-6">
          <span aria-hidden>{p.File[2] ? "▸" : "·"}</span>
          <code className="min-w-0 flex-1 break-all">{p.File[0]}</code>
          <span className="text-muted">{p.File[1]}</span>
        </div>
      );
    if ("Details" in p) return <Details value={p.Details} />;
    if ("Link" in p) {
      const [href, title] = p.Link;
      const url = URL.parse(href);
      if (!url || !["http:", "https:"].includes(url.protocol))
        return <span>{title || href}</span>;
      return (
        <>
          <a
            className="text-accent hover:underline"
            href={url.href}
            target="_blank"
            rel="noopener noreferrer"
          >
            {title || url.hostname}
          </a>
          {title && title !== href && title !== url.hostname && (
            <span className="block text-xs text-muted">{url.hostname}</span>
          )}
        </>
      );
    }
    if ("Markdown" in p) return <MessageMarkdown content={p.Markdown} />;
    if ("Tool" in p)
      return <span className="font-medium">{toolLabel(t, p.Tool)}</span>;
    if ("Status" in p)
      return (
        <Chip size="sm" variant="soft" color={p.Status[1]}>
          {p.Status[0]}
        </Chip>
      );
    if ("Note" in p)
      return <span className="whitespace-pre-wrap text-muted">{p.Note}</span>;
    if ("Time" in p)
      return (
        <time dateTime={p.Time}>
          {isNaN(Date.parse(p.Time))
            ? p.Time
            : new Date(p.Time).toLocaleString(numberLocale)}
        </time>
      );
    if ("Number" in p)
      return (
        <span className="font-mono tabular-nums">
          {Number(p.Number).toLocaleString(numberLocale)}
        </span>
      );
    if ("Text" in p)
      return <span className="whitespace-pre-wrap">{p.Text}</span>;
    return (
      <code className="text-xs">{"Path" in p ? path(p.Path) : p.Mono}</code>
    );
  }
  return parts.map((p, i) => (
    <div className="min-w-0 [overflow-wrap:anywhere]" key={i}>
      {render(p)}
    </div>
  ));
}

const Reader = lazy(async () => {
  const rust = await loadRust();
  return {
    default: function Reader({ input }: { input: string }) {
      const { locale, showDiagnostics } = useI18n();
      const parts: Parts = useMemo(
        () =>
          JSON.parse(
            rust.tool_details(input, locale === "en", showDiagnostics),
          ),
        [input, locale, showDiagnostics],
      );
      return <PartsView parts={parts} />;
    },
  };
});

function Content({
  label,
  ...input
}: {
  label?: string;
  kind: string;
  value: unknown;
  [key: string]: unknown;
}) {
  return (
    <Suspense fallback={null}>
      <div
        aria-label={label}
        className="min-w-0 space-y-3 text-sm empty:hidden"
      >
        <Reader input={JSON.stringify(input)} />
      </div>
    </Suspense>
  );
}
export function ActivityRequest({
  name,
  arguments: value,
  ...options
}: {
  name: string;
  arguments: unknown;
  network?: boolean;
  justification?: string;
  hasChanges?: boolean;
}) {
  const { t } = useI18n();
  return (
    <Content
      label={t("Aktionsdetails: {action}", {
        action: toolLabel(t, name, value),
      })}
      kind="request"
      name={name}
      value={value}
      {...options}
    />
  );
}
export function ActivityResult(props: {
  name: string;
  value: unknown;
  failed?: boolean;
}) {
  return <Content kind="result" {...props} />;
}
export function ActivityContent({ content }: { content: string }) {
  return <Content kind="content" value={content} />;
}
export function ActivityOutput({ content }: { content: string }) {
  return <Content kind="output" value={content} />;
}
export function ActivityValue({ value }: { value: unknown }) {
  return <Content kind="value" value={value} />;
}
export function ActivityFields(props: {
  value: Record<string, unknown>;
  omit?: string[];
}) {
  return <Content kind="fields" {...props} />;
}
