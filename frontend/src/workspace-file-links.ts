import { createContext } from "react";

export type WorkspaceFileLocation = {
  path: string;
  url: string;
  line?: number;
};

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
