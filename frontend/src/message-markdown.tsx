import { Link } from "@heroui/react";
import {
  createElement,
  Fragment,
  lazy,
  memo,
  Suspense,
  useContext,
  useId,
  type ReactNode,
} from "react";
import { useI18n } from "./preferences";
import { AttachmentLink, AttachmentLinks } from "./attachment-list";
import { FileLink } from "./file-link";
import { CodeSnippet } from "./code-snippet";
import { MessageMath } from "./message-math";
import { loadRust } from "./rust";
import {
  WorkspaceFileContext,
  workspaceFileURL,
  workspaceLink,
} from "./workspace-file-links";

const linkStyle = "inline break-all text-sm underline underline-offset-4";

function MessageLink({
  href,
  documentPath,
  children,
}: {
  href?: string;
  documentPath?: string;
  children: ReactNode;
}) {
  const links = useContext(AttachmentLinks);
  const files = useContext(WorkspaceFileContext);
  if (links && href) {
    const path = href.startsWith(window.location.origin + "/")
      ? href.slice(window.location.origin.length)
      : href;
    const target = links.get(path.replace(/\?download=1$/, ""));
    if (target)
      return (
        <AttachmentLink {...target}>
          {!children || children === href ? target.attachment.name : children}
        </AttachmentLink>
      );
  }

  const location = files && workspaceLink(href, files, documentPath);
  if (location) {
    return (
      <FileLink
        path={location.path}
        line={location.line}
        href={workspaceFileURL(files.projectId, files.agentId, location.path)}
        onOpen={() => files.open(location)}
        onWarm={() => files.warm?.(location.path)}
      >
        {children || location.path}
      </FileLink>
    );
  }
  // Workspace paths (including line suffixes) were resolved above.
  if (
    !href ||
    /[\x00-\x1f\x7f\\]/.test(href) ||
    (/^[^/?#]*:/.test(href) && !/^(?:https?|mailto|irc|ircs|xmpp):/i.test(href))
  )
    return <>{children}</>;
  return (
    <Link
      href={href}
      target="_blank"
      rel="noopener noreferrer"
      className={linkStyle}
    >
      {children}
    </Link>
  );
}

type Props = {
  content: string;
  documentPath?: string;
  line?: number;
  renderMath?: boolean;
  preview?: boolean;
};
type Token = [string, string, boolean];
const styles: Record<string, string> = {
  ul: "list-disc space-y-1 pl-5",
  ol: "list-decimal space-y-1 pl-5",
  blockquote: "border-l-2 border-border pl-4 text-muted",
  th: "border-b border-border bg-default px-3 py-2 font-medium",
  td: "border-b border-border px-3 py-2 align-top",
};

// The Rust parser emits a closed set of structural tags. Raw HTML is text.
// Keep browser-specific actions on confirmed answers only.
function PlainText({ content }: Props) {
  return <span className="whitespace-pre-wrap">{content}</span>;
}
const RichText = lazy(async () => {
  const rust = await loadRust().catch(() => null);
  if (!rust) return { default: PlainText };
  const { markup } = rust;
  function Body({ content, documentPath, line, renderMath, preview }: Props) {
    const { t } = useI18n();
    const files = useContext(WorkspaceFileContext);
    const id = useId();
    const tokens: Token[] = JSON.parse(
      markup(content, !!renderMath, line ?? 0),
    );
    let i = 0;
    function element(
      tag: string,
      value: string,
      nodes: ReactNode[],
    ): ReactNode {
      const children = nodes.length === 1 ? nodes[0] : nodes;
      switch (tag) {
        case "text":
          return value;
        case "heading":
          return value === "h1" || value === "h2" ? (
            <h3
              className={
                value === "h1"
                  ? "pt-2 text-lg font-medium"
                  : "pt-2 text-base font-medium"
              }
            >
              {children}
            </h3>
          ) : (
            <h4 className="pt-2 font-medium">{children}</h4>
          );
        case "math":
          return <MessageMath source={value} />;
        case "code":
          return (
            <code className="rounded bg-default px-1 py-0.5 font-mono text-[0.9em]">
              {value}
            </code>
          );
        case "pre":
          return (
            <CodeSnippet
              text={nodes.join("").replace(/\n$/, "")}
              label={value || t("Code")}
              copyDisabled={preview}
            />
          );
        case "thead":
          return (
            <thead>
              <tr>{children}</tr>
            </thead>
          );
        case "table":
          return (
            <div
              role="region"
              aria-label={t("Tabelle aus der Agentenantwort")}
              tabIndex={0}
              className="overflow-x-auto rounded-lg border border-border outline-none focus-visible:ring-2 focus-visible:ring-focus"
            >
              <table className="w-full text-left text-sm">
                {nodes[0]}
                <tbody>{nodes.slice(1)}</tbody>
              </table>
            </div>
          );
        case "br":
          return (
            <>
              <br />
              {"\n"}
            </>
          );
        case "hr":
          return <hr />;
        case "task":
          return <input type="checkbox" disabled checked={value === "true"} />;
        case "footnote":
          return (
            <aside id={id + value}>
              <sup>{value}</sup> {children}
            </aside>
          );
        case "reference":
          return (
            <sup>
              {preview ? (
                value
              ) : (
                <button
                  type="button"
                  className={linkStyle}
                  onClick={() =>
                    document
                      .getElementById(id + value)
                      ?.scrollIntoView({ block: "center" })
                  }
                >
                  {value}
                </button>
              )}
            </sup>
          );
        case "img":
        case "a": {
          const label = nodes.length
            ? children
            : tag === "img"
              ? t("Bild öffnen")
              : value;
          if (preview) return <span className={linkStyle}>{label}</span>;
          if (tag === "img" && files && documentPath) {
            const location = workspaceLink(value, files, documentPath);
            if (location)
              return (
                <img
                  src={
                    workspaceFileURL(
                      files.projectId,
                      files.agentId,
                      location.path,
                    ) + "&preview=image"
                  }
                  alt={typeof label === "string" ? label : ""}
                  loading="lazy"
                  decoding="async"
                  className="h-auto max-w-full"
                />
              );
          }
          return (
            <MessageLink href={value} documentPath={documentPath}>
              {label}
            </MessageLink>
          );
        }
        default:
          return createElement(
            tag,
            {
              className: styles[tag],
              start: tag === "ol" ? Number(value) : undefined,
            },
            children,
          );
      }
    }
    function parse(root = false): ReactNode[] {
      const nodes: ReactNode[] = [];
      while (i < tokens.length) {
        const index = i;
        const [tag, value, marked] = tokens[i++];
        if (tag === "/") break;
        // Block and hard breaks must survive text selection and copy.
        if (root && nodes.length) nodes.push("\n");
        if (tag === "text" && !marked) {
          nodes.push(value);
          continue;
        }
        const leaf = [
          "text",
          "math",
          "code",
          "task",
          "reference",
          "br",
          "hr",
        ].includes(tag);
        const child = element(tag, value, leaf ? [] : parse());
        nodes.push(
          marked ? (
            <div
              key={index}
              data-line={line}
              className="rounded bg-accent-soft"
            >
              {child}
            </div>
          ) : (
            <Fragment key={index}>{child}</Fragment>
          ),
        );
      }
      return nodes;
    }
    return <>{parse(true)}</>;
  }
  return { default: Body };
});

export const MessageMarkdown = memo(function MessageMarkdown(props: Props) {
  return (
    <div className="min-w-0 space-y-3 break-words text-sm leading-7 whitespace-normal [overflow-wrap:anywhere]">
      <Suspense fallback={<PlainText {...props} />}>
        <RichText {...props} />
      </Suspense>
    </div>
  );
});
