import { Link } from "@heroui/react";
import { createPortal } from "react-dom";
import {
  lazy,
  memo,
  Suspense,
  useContext,
  useLayoutEffect,
  useMemo,
  useRef,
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
  type WorkspaceFileLocation,
} from "./workspace-file-links";

const linkStyle = "inline break-all text-sm underline underline-offset-4";

function MessageLink({
  href,
  location,
  children,
}: {
  href?: string;
  location?: WorkspaceFileLocation;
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

  if (location && files) {
    return (
      <FileLink
        path={location.path}
        line={location.line}
        href={location.url}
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
    !/^(?:https?:\/\/|(?:mailto|irc|ircs|xmpp):|#)/i.test(href)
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
function PlainText({ content }: Props) {
  return <span className="whitespace-pre-wrap">{content}</span>;
}

// Rust owns the document. The remaining widgets need the conversation's
// React contexts for attachments, syntax highlighting and formulas.
const RichText = lazy(async () => {
  const rust = await loadRust().catch(() => null);
  if (!rust) return { default: PlainText };
  function Body({ content, documentPath, line, renderMath, preview }: Props) {
    const { t } = useI18n();
    const files = useContext(WorkspaceFileContext);
    const host = useRef<HTMLDivElement>(null);
    const code = t("Code");
    const { projectId, agentId, directory } = files ?? {};
    const { root, widgets } = useMemo(() => {
      const root = document.createElement("div");
      const widgets: ReactNode[] = [];
      rust.render_document(
        root,
        content,
        JSON.stringify({
          group: projectId,
          agent: agentId,
          directory,
          document: documentPath,
          line,
          math: renderMath,
          preview,
        }),
        (
          slot: HTMLElement,
          kind: string,
          value: string,
          body: HTMLElement | string | null,
          resolved?: string,
        ) => {
          let child: ReactNode;
          if (kind === "math") child = <MessageMath source={value} />;
          else if (kind === "code")
            child = (
              <CodeSnippet
                text={String(body)}
                label={value || code}
                copyDisabled={preview}
              />
            );
          else if (body instanceof HTMLElement) {
            const label = body.childElementCount ? (
              <span
                ref={(el) => {
                  el?.replaceChildren(body);
                }}
              />
            ) : (
              body.textContent
            );
            child = (
              <MessageLink
                href={value}
                location={resolved ? JSON.parse(resolved) : undefined}
              >
                {label}
              </MessageLink>
            );
          }
          widgets.push(createPortal(child, slot));
        },
      );
      return { root, widgets };
    }, [
      content,
      documentPath,
      projectId,
      agentId,
      directory,
      line,
      renderMath,
      preview,
      code,
    ]);
    useLayoutEffect(() => {
      host.current?.replaceChildren(root);
      if (line)
        root.querySelector("[data-line]")?.scrollIntoView({ block: "center" });
    }, [root, line]);
    return (
      <>
        <div ref={host} />
        {widgets}
      </>
    );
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
