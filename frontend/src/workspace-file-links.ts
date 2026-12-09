import { createContext } from "react";
import { relativeProjectPath } from "./project-path";

export type WorkspaceFileLinks = {
  projectId: string;
  agentId: string;
  directory: string;
  open: (path: string) => void;
  warm?: (path: string) => void;
};

export const WorkspaceFileContext = createContext<WorkspaceFileLinks | null>(
  null,
);

const guestScratch = "/tmp/zentrale/";

export function workspaceLink(
  href: string | undefined,
  links: WorkspaceFileLinks,
  documentPath?: string,
) {
  if (!href || /^(?:[a-z][a-z\d+.-]*:|\/\/|#|\?)/i.test(href)) return;
  let pathname: string;
  try {
    pathname = decodeURIComponent(href.split(/[?#]/, 1)[0]);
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
    ? (scratch ? guestScratch : "") + parts.join("/")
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
