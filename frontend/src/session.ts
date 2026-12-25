import { createContext, useContext } from "react";
import type { Status } from "./generated";

export const SESSION_QUERY =
  "query{status{needsSetup authenticated oidc user{id username name role}}}";

// Application-specific WebSocket close code; HTTP handshakes still return 401.
export const SESSION_EXPIRED = 4401;

export type SessionData = {
  status: Pick<Status, "needsSetup" | "authenticated" | "oidc"> & {
    user?: Pick<
      NonNullable<Status["user"]>,
      "id" | "username" | "name" | "role"
    > | null;
  };
};

export const SessionUserContext =
  createContext<SessionData["status"]["user"]>(null);

export function useSessionUser() {
  return useContext(SessionUserContext);
}

export class AuthenticationError extends Error {
  constructor() {
    super("authentication required");
    this.name = "AuthenticationError";
  }
}

export type GraphQLError = {
  message: string;
  extensions?: { code?: string };
};

export type GraphQLResult<T = unknown> = {
  data?: T;
  errors?: GraphQLError[];
};

export class ResourceUnavailable extends Error {}

export function queryError(errors: GraphQLError[]) {
  const message = errors.map((error) => error.message).join("\n");
  return errors.some(
    (error) => error.extensions?.code === "RESOURCE_UNAVAILABLE",
  )
    ? new ResourceUnavailable(message)
    : new Error(message);
}

export function requiresAuthentication(errors: GraphQLError[] = []) {
  return errors.some((error) => error.extensions?.code === "UNAUTHENTICATED");
}
