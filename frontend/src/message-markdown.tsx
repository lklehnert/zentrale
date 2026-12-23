import { Link } from "@heroui/react";
import type { Root } from "hast";
import {
  isValidElement,
  memo,
  useContext,
  useMemo,
  type ReactNode,
} from "react";
import Markdown, { defaultUrlTransform, type Components } from "react-markdown";
import remarkGfm from "remark-gfm";

import { useI18n } from "./preferences";
import { AttachmentLink, AttachmentLinks } from "./attachment-list";
import { FileLink } from "./file-link";
import { CodeSnippet } from "./code-snippet";
import { MessageMath } from "./message-math";
import { mathClass, remarkMessageMath } from "./message-math-syntax";
import {
  WorkspaceFileContext,
  workspaceFileURL,
  workspaceLink,
} from "./workspace-file-links";

function CodeBlock({
  children,
  copyDisabled,
}: {
  children?: ReactNode;
  copyDisabled?: boolean;
}) {
  const { t } = useI18n();
  const code = isValidElement<{ children?: ReactNode; className?: string }>(
    children,
  )
    ? children.props
    : undefined;
  const text = String(code?.children ?? "").replace(/\n$/, "");
  const language = code?.className?.replace("language-", "") || t("Code");

  return (
    <CodeSnippet text={text} label={language} copyDisabled={copyDisabled} />
  );
}

const markdownPlugins = [remarkGfm];
const responsePlugins = [remarkGfm, remarkMessageMath];

const components: Components = {
  span: ({ className, children }) =>
    className === mathClass && typeof children === "string" ? (
      <MessageMath source={children} />
    ) : (
      <span className={className}>{children}</span>
    ),
  h1: ({ children }) => (
    <h3 className="pt-2 text-lg font-medium">{children}</h3>
  ),
  h2: ({ children }) => (
    <h3 className="pt-2 text-base font-medium">{children}</h3>
  ),
  h3: ({ children }) => <h4 className="pt-2 font-medium">{children}</h4>,
  h4: ({ children }) => <h4 className="font-medium">{children}</h4>,
  ul: ({ children }) => (
    <ul className="list-disc space-y-1 pl-5">{children}</ul>
  ),
  ol: ({ children }) => (
    <ol className="list-decimal space-y-1 pl-5">{children}</ol>
  ),
  blockquote: ({ children }) => (
    <blockquote className="border-l-2 border-border pl-4 text-muted">
      {children}
    </blockquote>
  ),
  pre: CodeBlock,
  code: ({ children, className }) => (
    <code
      className={
        className || "rounded bg-default px-1 py-0.5 font-mono text-[0.9em]"
      }
    >
      {children}
    </code>
  ),
  table: function MarkdownTable({ children }) {
    const { t } = useI18n();
    return (
      <div
        role="region"
        aria-label={t("Tabelle aus der Agentenantwort")}
        tabIndex={0}
        className="overflow-x-auto rounded-lg border border-border outline-none focus-visible:ring-2 focus-visible:ring-focus"
      >
        <table className="w-full text-left text-sm">{children}</table>
      </div>
    );
  },
  th: ({ children }) => (
    <th className="border-b border-border bg-default px-3 py-2 font-medium">
      {children}
    </th>
  ),
  td: ({ children }) => (
    <td className="border-b border-border px-3 py-2 align-top">{children}</td>
  ),
};

const linkStyle = "inline break-all text-sm underline underline-offset-4";

// Keep the normal layout without exposing navigation, file requests or
// clipboard actions before the final receipt has been checked.
const previewComponents: Components = {
  ...components,
  a: ({ children }) => <span className={linkStyle}>{children}</span>,
  img: function PreviewImage({ alt }) {
    const { t } = useI18n();
    return <span className={linkStyle}>{alt || t("Bild öffnen")}</span>;
  },
  pre: ({ children }) => <CodeBlock copyDisabled>{children}</CodeBlock>,
};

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

function markSourceLine(line: number) {
  return (tree: Root) => {
    if (line > (tree.position?.end.line ?? 0)) return;
    const index = tree.children.findIndex(
      (node) =>
        node.type === "element" && (node.position?.end.line ?? 0) >= line,
    );
    const block = tree.children[index];
    if (block?.type !== "element") return;
    tree.children[index] = {
      type: "element",
      tagName: "div",
      properties: { dataLine: line, className: ["rounded", "bg-accent-soft"] },
      children: [block],
    };
  };
}

export const MessageMarkdown = memo(function MessageMarkdown({
  content,
  documentPath,
  line,
  renderMath = false,
  preview = false,
}: {
  content: string;
  documentPath?: string;
  line?: number;
  renderMath?: boolean;
  preview?: boolean;
}) {
  const files = useContext(WorkspaceFileContext);
  const renderers = useMemo<Components>(() => {
    return {
      ...components,
      a: ({ href, children }) => (
        <MessageLink href={href} documentPath={documentPath}>
          {children}
        </MessageLink>
      ),
      img: function ImageLink({ alt, src }) {
        const { t } = useI18n();
        const location =
          files && documentPath && workspaceLink(src, files, documentPath);
        if (location) {
          const url = workspaceFileURL(
            files.projectId,
            files.agentId,
            location.path,
          );
          return (
            <img
              src={`${url}&preview=image`}
              alt={alt ?? ""}
              loading="lazy"
              decoding="async"
              className="h-auto max-w-full"
            />
          );
        }
        return (
          <MessageLink href={src} documentPath={documentPath}>
            {alt || t("Bild öffnen")}
          </MessageLink>
        );
      },
    };
  }, [files, documentPath]);
  return (
    <div className="min-w-0 space-y-3 break-words text-sm leading-7 whitespace-normal [overflow-wrap:anywhere]">
      <Markdown
        remarkPlugins={renderMath ? responsePlugins : markdownPlugins}
        rehypePlugins={line ? [[markSourceLine, line]] : undefined}
        components={preview ? previewComponents : renderers}
        urlTransform={(href) =>
          defaultUrlTransform(href) ||
          (files && workspaceLink(href, files, documentPath) ? `./${href}` : "")
        }
      >
        {content}
      </Markdown>
    </div>
  );
});
