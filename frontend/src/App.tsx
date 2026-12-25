import { Button } from "@heroui/react";
import { useEffect } from "react";

import { useAPI, useQuery } from "./api";
import { Authentication } from "./authentication";
import { Keys, Machines, Providers } from "./config";
import { AdminSettings, Settings } from "./settings";
import { SESSION_QUERY, SessionUserContext, type SessionData } from "./session";
import { useRoute } from "./navigation";
import { useI18n } from "./preferences";
import { Projects, ConversationView } from "./projects";
import { ApplicationShell } from "./shell";
import { Failure, Loading } from "./ui";
import { NewChat } from "./short-chats";
import { OfficePreviews } from "./office-preview";
import { RustView } from "./rust-view";

export default function App() {
  const { t } = useI18n();

  const api = useAPI();
  const { data, error, loading, retry } = useQuery<SessionData>(SESSION_QUERY);
  const { page, projectId, params, home } = useRoute();
  const authenticated = Boolean(data?.status.authenticated);
  const oidc = Boolean(data?.status.oidc);
  const userId = data?.status.user?.id ?? "";
  const redirectToOIDC = !authenticated && oidc;

  useEffect(() => {
    api.setSessionIdentity(userId, oidc);
    if (authenticated) api.connect();
    return () => api.disconnect();
  }, [api, authenticated, oidc, userId]);

  useEffect(() => {
    if (redirectToOIDC) location.replace("/auth/oidc/start");
  }, [redirectToOIDC]);

  if (loading || redirectToOIDC) {
    return <Loading />;
  }

  if (error && !data) {
    return (
      <main className="max-w-lg mx-auto p-8">
        <Failure message={error} />
        <Button className="mt-4 min-h-11" onPress={retry}>
          {t("Erneut verbinden")}
        </Button>
      </main>
    );
  }

  if (!authenticated) {
    return <Authentication setup={Boolean(data?.status.needsSetup)} />;
  }

  const admin = data?.status.user?.role === "admin";
  const personal = !admin || params.get("scope") === "personal";

  if (page === "editor") {
    const target = "/app/editor.html" + location.hash;
    location.replace(target);
    return null;
  }

  return (
    <SessionUserContext.Provider value={data?.status.user}>
      <ApplicationShell key={userId}>
        <OfficePreviews scope={`${page}/${projectId}`}>
          <Failure message={error} onRetry={() => api.refresh()} />
          {page === "projects" && !projectId && <Projects />}
          {page === "chats" && !projectId && (
            <NewChat key={home ? "home" : "draft"} persistDraft={!home} />
          )}
          {(page === "chats" || page === "projects") && projectId && (
            <ConversationView
              key={page + "/" + projectId}
              legacy={page === "projects" ? projectId : ""}
              agentId={
                page === "chats" ? projectId : (params.get("agent") ?? "")
              }
            />
          )}
          {page === "usage" &&
            (admin ? (
              <RustView view="UsageDashboard" />
            ) : (
              <Failure message={t("Nur für Administratoren verfügbar.")} />
            ))}
          {page === "machines" && (
            <Machines key={String(personal)} personal={personal} />
          )}
          {page === "keys" && (
            <Keys key={String(personal)} personal={personal} />
          )}
          {page === "providers" && (
            <Providers key={String(personal)} personal={personal} />
          )}
          {page === "settings" && <Settings admin={admin} />}
          {page === "admin-settings" &&
            (admin ? (
              <AdminSettings />
            ) : (
              <Failure message={t("Nur für Administratoren verfügbar.")} />
            ))}
        </OfficePreviews>
      </ApplicationShell>
    </SessionUserContext.Provider>
  );
}
