import {
  Alert,
  Button,
  Card,
  FieldError,
  Input,
  Label,
  Link,
  TextField,
  buttonVariants,
} from "@heroui/react";
import { useEffect, useRef, useState } from "react";

import { useAPI } from "./api";
import {
  browserLoginRedirectURI,
  type LoginProtocol,
  useBrowserLogin,
} from "./browser-login";
import type { Provider, ProviderLogin } from "./generated";
import { useI18n } from "./preferences";
import { Failure, Inspect, Loading, useAction } from "./ui";

const loginFields =
  "id providerId method status verificationUrl userCode interval expiresAt error";

const loginProtocol: LoginProtocol<ProviderLogin> = {
  begin: (api, providerId) =>
    api
      .query<{ beginProviderLogin: ProviderLogin }>(
        `mutation($providerId:String!,$redirectUri:String){beginProviderLogin(providerId:$providerId,redirectUri:$redirectUri){${loginFields}}}`,
        { providerId, redirectUri: browserLoginRedirectURI() },
      )
      .then((result) => result.beginProviderLogin),
  cancel: (api, _providerId, id) =>
    api.query("mutation($id:String!){cancelProviderLogin(id:$id)}", { id }),
  watch: (api, _providerId, id, onLogin, onError) =>
    api.watch<{ providerLogin: ProviderLogin | null }>(
      `query($id:String!){providerLogin(id:$id){${loginFields}}}`,
      { id },
      (result) => onLogin(result.providerLogin),
      onError,
    ),
};

export function ProviderSignIn({
  provider,
  onClose,
  embedded = false,
}: {
  provider: Provider;
  onClose: () => void;
  embedded?: boolean;
}) {
  const api = useAPI();
  const { t, numberLocale } = useI18n();
  const { login, setLogin, error, restart } = useBrowserLogin(
    provider.id,
    loginProtocol,
  );
  const [code, setCode] = useState("");
  const [copied, setCopied] = useState(false);
  const codeInput = useRef<HTMLInputElement>(null);
  const finishButton = useRef<HTMLButtonElement>(null);
  const action = useAction();
  useEffect(() => {
    // Completion removes the code/copy controls. Keep focus inside the modal
    // so Escape and keyboard navigation still work after a server-pushed login.
    if (login?.status === "connected")
      finishButton.current?.focus({ preventScroll: true });
  }, [login?.status]);
  useEffect(() => {
    setCode("");
    setCopied(false);
  }, [provider.id, login?.id]);

  const failed = Boolean(
    error ||
    login?.status === "error" ||
    login?.status === "expired" ||
    login?.status === "cancelled",
  );
  const body = (
    <div className="space-y-5">
      <Failure
        message={
          error ||
          (login?.method !== "browser" || login.status !== "pending"
            ? login?.error
            : undefined)
        }
      />
      {!login && !error && <Loading />}
      {login?.status === "pending" && !error && (
        <>
          <p className="text-sm leading-6 text-muted">
            {t(
              login.method === "device"
                ? "Diesen Code auf der Anmeldeseite eingeben. Die Zentrale erkennt die Anmeldung automatisch."
                : login.method === "oauth"
                  ? "Auf der Anmeldeseite zustimmen. Die Zentrale erkennt die Anmeldung automatisch."
                  : "Bei OpenRouter anmelden und den angezeigten Code hier einfügen.",
            )}
          </p>
          {login.userCode && (
            <Card variant="secondary">
              <Card.Content className="flex-row flex-wrap items-center justify-between gap-3">
                <div className="min-w-0 space-y-2">
                  <p className="text-xs text-muted">{t("Anmeldecode")}</p>
                  <p className="break-all font-mono text-2xl tracking-wider select-all">
                    {login.userCode}
                  </p>
                </div>
                <Button
                  className="min-h-11"
                  variant="secondary"
                  onPress={() =>
                    action.run(async () => {
                      await navigator.clipboard.writeText(login.userCode);
                      setCopied(true);
                    })
                  }
                >
                  {t(copied ? "Kopiert" : "Code kopieren")}
                </Button>
              </Card.Content>
            </Card>
          )}
          <Link
            href={login.verificationUrl}
            target="_blank"
            rel="noopener noreferrer"
            className={buttonVariants({
              className: "min-h-11",
              variant: "primary",
            })}
          >
            {t("Anmeldeseite öffnen ↗")}
          </Link>
          {login.method === "device" || login.method === "oauth" ? (
            <p role="status" className="text-sm text-muted">
              {t("Warte auf Anmeldung im Browser …")}
            </p>
          ) : (
            <form
              className="space-y-4 border-t border-border pt-4"
              onSubmit={(event) => {
                event.preventDefault();
                if (!code.trim()) {
                  codeInput.current?.focus();
                  return;
                }

                void action.run(async () => {
                  const result = await api.query<{
                    pollProviderLogin: ProviderLogin;
                  }>(
                    `mutation($id:String!,$code:String!){pollProviderLogin(id:$id,code:$code){${loginFields}}}`,
                    { id: login.id, code: code.trim() },
                  );
                  setLogin(result.pollProviderLogin);
                  if (result.pollProviderLogin.error)
                    codeInput.current?.focus();
                });
              }}
            >
              <TextField
                className="gap-2"
                value={code}
                onChange={setCode}
                isRequired
                isInvalid={Boolean(login.error)}
                autoComplete="off"
              >
                <Label>{t("Anmeldecode")}</Label>
                <Input ref={codeInput} className="min-h-11" />
                <FieldError>
                  {login.error ? t(login.error) : undefined}
                </FieldError>
              </TextField>
              <Button
                type="submit"
                className="min-h-11"
                isPending={action.busy}
                isDisabled={!code.trim()}
              >
                {t("Verbinden")}
              </Button>
            </form>
          )}
          {login.expiresAt && (
            <p className="text-xs text-muted">
              {t("Code gültig bis {time}", {
                time: new Date(login.expiresAt).toLocaleTimeString(
                  numberLocale,
                  { hour: "2-digit", minute: "2-digit" },
                ),
              })}
            </p>
          )}
        </>
      )}
      <Failure message={action.error} />
      {login?.status === "connected" && (
        <Alert role="status" status="success">
          <Alert.Indicator />
          <Alert.Content>
            <Alert.Title>{t("Provider verbunden")}</Alert.Title>
            <Alert.Description>
              {t("Verbunden. Die verfügbaren Modelle werden geladen.")}
            </Alert.Description>
          </Alert.Content>
        </Alert>
      )}
      <div className="flex flex-wrap justify-end gap-2 border-t border-border pt-4">
        {failed && (
          <Button className="min-h-11" onPress={restart}>
            {t("Anmeldung erneut starten")}
          </Button>
        )}
        <Button
          ref={finishButton}
          className="min-h-11"
          variant="secondary"
          onPress={onClose}
        >
          {t(login?.status === "connected" ? "Modelle ansehen" : "Schließen")}
        </Button>
      </div>
    </div>
  );

  return embedded ? (
    body
  ) : (
    <Inspect
      title={`${t("Provider verbinden")} · ${provider.name}`}
      onClose={onClose}
    >
      {body}
    </Inspect>
  );
}
