import { useEffect, useRef, useState } from "react";

import { type API, useAPI } from "./api";

export function browserLoginRedirectURI() {
  const base =
    (globalThis as typeof globalThis & { __ZENTRALE_PREVIEW_BASE__?: string })
      .__ZENTRALE_PREVIEW_BASE__ ?? "/";

  return new URL(`${base.replace(/\/$/, "")}/oauth/callback`, location.origin)
    .href;
}

export type LoginProtocol<Login> = {
  begin(api: API, resourceId: string): Promise<Login>;
  cancel(api: API, resourceId: string, loginId: string): Promise<unknown>;
  watch(
    api: API,
    resourceId: string,
    loginId: string,
    onLogin: (login: Login | null) => void,
    onError: (error: Error) => void,
  ): () => void;
};

export function useBrowserLogin<Login extends { id: string; status: string }>(
  resourceId: string,
  protocol: LoginProtocol<Login>,
) {
  const api = useAPI();
  const [login, setLogin] = useState<Login>();
  const [error, setError] = useState("");
  const [attempt, setAttempt] = useState(0);
  const request = useRef<{
    resourceId: string;
    attempt: number;
    promise: Promise<Login>;
  }>(undefined);
  const lifecycle = useRef(0);

  useEffect(() => {
    let active = true;
    const generation = ++lifecycle.current;
    setLogin(undefined);
    setError("");
    if (
      request.current?.attempt !== attempt ||
      request.current.resourceId !== resourceId
    ) {
      request.current = {
        resourceId,
        attempt,
        promise: protocol.begin(api, resourceId),
      };
    }

    const { promise } = request.current;
    void promise.then(
      (value) => {
        if (active) setLogin(value);
      },
      (failure: Error) => {
        if (active) setError(failure.message);
      },
    );
    return () => {
      active = false;
      // StrictMode immediately reuses an in-flight begin request.
      queueMicrotask(() => {
        if (
          lifecycle.current !== generation &&
          request.current?.promise === promise
        ) {
          return;
        }
        void promise
          .then(({ id }) => protocol.cancel(api, resourceId, id))
          .catch(() => {});
      });
    };
  }, [api, resourceId, attempt, protocol]);

  const loginId = login?.id;
  useEffect(() => {
    if (!loginId) return;
    return protocol.watch(
      api,
      resourceId,
      loginId,
      (value) => {
        if (value) {
          setLogin(value);
          setError("");
        } else {
          setLogin((previous) =>
            previous ? { ...previous, status: "cancelled" } : previous,
          );
          setError("This login is no longer current; start again.");
        }
      },
      (failure) => setError(failure.message),
    );
  }, [api, resourceId, loginId, protocol]);

  return {
    login,
    setLogin,
    error,
    restart: () => setAttempt((value) => value + 1),
  };
}
