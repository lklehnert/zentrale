import { Button } from "@heroui/react";
import { useEffect, useRef, useState } from "react";

import { type API, useAPI } from "./api";
import { useI18n } from "./preferences";
import { Failure, Loading } from "./ui";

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

function captureCallback() {
  if (!location.pathname.endsWith("/oauth/callback")) {
    return undefined;
  }

  const parameters = new URLSearchParams(location.search);
  const code = parameters.getAll("code");
  const state = parameters.getAll("state");

  // Remove codes and provider-supplied error text before rendering or making
  // any application requests. Never persist the grant or replay it on reload.
  history.replaceState(null, "", location.pathname);

  if (
    parameters.has("error") ||
    code.length !== 1 ||
    state.length !== 1 ||
    !code[0] ||
    !state[0] ||
    code[0].length > 4096 ||
    state[0].length > 1024
  ) {
    return { valid: false, code: "", state: "" };
  }

  return { valid: true, code: code[0], state: state[0] };
}

const callback = captureCallback();

export const isBrowserLoginCallback = callback !== undefined;

export function BrowserLoginCallback() {
  const api = useAPI();
  const { t } = useI18n();
  const request = useRef<Promise<boolean> | undefined>(undefined);
  const [status, setStatus] = useState<"waiting" | "complete" | "error">(
    "waiting",
  );

  useEffect(() => {
    let active = true;
    if (!request.current) {
      request.current = callback?.valid
        ? api
            .query<{ completeBrowserLogin: boolean }>(
              "mutation($state:String!,$code:String!){completeBrowserLogin(state:$state,code:$code)}",
              { state: callback.state, code: callback.code },
            )
            .then((result) => result.completeBrowserLogin)
        : Promise.resolve(false);
    }

    void request.current.then(
      (complete) => {
        if (active) setStatus(complete ? "complete" : "error");
      },
      () => {
        if (active) setStatus("error");
      },
    );

    return () => {
      active = false;
    };
  }, [api]);

  return (
    <main className="mx-auto max-w-lg space-y-5 p-8">
      <h1 className="text-xl font-medium">{t("Browser-Anmeldung")}</h1>
      {status === "waiting" && <Loading />}
      {status === "complete" && (
        <p role="status">
          {t("Anmeldung übermittelt. Kehre zum ursprünglichen Fenster zurück.")}
        </p>
      )}
      {status === "error" && (
        <Failure
          message={t(
            "Diese Anmeldung konnte nicht abgeschlossen werden. Starte sie im ursprünglichen Fenster erneut.",
          )}
        />
      )}
      <Button
        variant="secondary"
        className="min-h-11"
        onPress={() => window.close()}
      >
        {t("Fenster schließen")}
      </Button>
    </main>
  );
}
