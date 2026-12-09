import { createContext } from "react";
import { relativeProjectPath } from "./project-path";

export type WorkspaceFileLocation = { path: string; line?: number };

export type WorkspaceFileLinks = {
  projectId: string;
  agentId: string;
  directory: string;
  open: (location: WorkspaceFileLocation) => void;
  warm?: (path: string) => void;
};

export const WorkspaceFileContext = createContext<WorkspaceFileLinks | null>(
  null,
);

const guestScratch = "/tmp/zentrale/";
const scheme = /^[a-z][a-z\d+.-]*:/i;

export function workspaceLink(
  href: string | undefined,
  links: WorkspaceFileLinks,
  documentPath?: string,
): WorkspaceFileLocation | undefined {
  if (!href || /^(?:\/\/|#|\?)/.test(href)) return;
  const [encodedPath] = href.split(/[?#]/, 1);
  const suffix = /:(\d+)$/.exec(encodedPath);
  const file = suffix ? encodedPath.slice(0, suffix.index) : encodedPath;
  if (scheme.test(file)) return;
  // A relative file such as README.md:11 resembles a URL scheme at the root.
  if (
    scheme.test(href) &&
    !/^(?:[\w.-]+\.[\w-]+|readme|license|makefile|dockerfile)$/i.test(file)
  )
    return;
  const fragment = /#L(\d+)$/i.exec(href);
  const line = Number(suffix?.[1] ?? fragment?.[1]);
  let pathname: string;
  try {
    pathname = decodeURIComponent(file);
  } catch {
    return;
  }
  if (/[\x00-\x1f\x7f\\]/.test(pathname)) return;
  const absoluteScratch = pathname.startsWith(guestScratch);
  const fromDocument = documentPath && !pathname.startsWith("/");
  const scratch =
    absoluteScratch || (fromDocument && documentPath.startsWith(guestScratch));
  const relative = absoluteScratch
    ? pathname.slice(guestScratch.length)
    : relativeProjectPath(pathname, links.directory, links.projectId);
  if (relative.startsWith("/")) return;
  const parts = fromDocument
    ? (scratch ? documentPath.slice(guestScratch.length) : documentPath)
        .split("/")
        .slice(0, -1)
    : [];
  for (const part of relative.split("/")) {
    if (part === "." || !part) continue;
    if (part === "..") {
      if (!parts.length) return;
      parts.pop();
    } else {
      parts.push(part);
    }
  }
  return parts.length
    ? {
        path: (scratch ? guestScratch : "") + parts.join("/"),
        line: Number.isSafeInteger(line) && line > 0 ? line : undefined,
      }
    : undefined;
}

export function workspaceFileURL(
  projectId: string,
  agentId: string,
  path: string,
) {
  const query = new URLSearchParams({ agent: agentId, path });
  return `/workspace-file/${encodeURIComponent(projectId)}?${query}`;
}
