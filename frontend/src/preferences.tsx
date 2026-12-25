import { loadRust } from "./rust";
import type { ReactNode } from "react";
import { createContext, useContext, useEffect, useState, useRef } from "react";

import names from "../../crates/transcript/src/activity/tools.json" with { type: "json" };
import labels from "../../crates/web/src/locale/en.json" with { type: "json" };
import errors from "../../crates/web/src/locale/de-errors.json" with { type: "json" };

const english: Record<string, string> = {
  ...Object.fromEntries(Object.values(names)),
  ...labels,
};
const germanErrors: Record<string, string> = errors;

type Locale = "de" | "en";

type Theme = "light" | "dark";

type Preferences = {
  locale: Locale;
  theme: Theme;
  setLocale: (locale: Locale) => void;
  setTheme: (theme: Theme) => void;
  showDiagnostics: boolean;
  setShowDiagnostics: (show: boolean) => void;
};

const PreferencesContext = createContext<Preferences | null>(null);

function savedPreference(key: string, fallback: string) {
  try {
    return localStorage.getItem(key) ?? fallback;
  } catch {
    return fallback;
  }
}

export function PreferencesProvider({ children }: { children: ReactNode }) {
  const [locale, setLocale] = useState<Locale>(() =>
    savedPreference("zentrale-locale", "de") === "en" ? "en" : "de",
  );
  const [theme, setTheme] = useState<Theme>(() =>
    savedPreference(
      "zentrale-theme",
      matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light",
    ) === "light"
      ? "light"
      : "dark",
  );
  const [showDiagnostics, setShowDiagnostics] = useState(
    () => savedPreference("zentrale-log-diagnostics", "false") === "true",
  );

  useEffect(() => {
    document.documentElement.lang = locale;
    document.documentElement.dataset.theme = theme;
    document.documentElement.classList.toggle("dark", theme === "dark");
    document.documentElement.classList.toggle("light", theme === "light");
  }, [locale, theme]);

  return (
    <PreferencesContext.Provider
      value={{
        locale,
        theme,
        setLocale,
        setTheme,
        showDiagnostics,
        setShowDiagnostics,
      }}
    >
      {children}
    </PreferencesContext.Provider>
  );
}

export function PreferenceControls({
  diagnostics = false,
}: {
  diagnostics?: boolean;
}) {
  const { setLocale, setTheme, setShowDiagnostics } = useI18n();
  const host = useRef<HTMLDivElement>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    let active = true;
    void loadRust()
      .then((rust) => {
        if (!active || !host.current) return;
        rust.display_controls(
          host.current,
          diagnostics,
          (locale: Locale, theme: Theme, details: boolean) => {
            if (!active) return;
            setLocale(locale);
            setTheme(theme);
            setShowDiagnostics(details);
          },
        );
      })
      .catch((e) => {
        if (active) setError(String(e));
      });
    return () => {
      active = false;
    };
  }, [diagnostics, setLocale, setTheme, setShowDiagnostics]);
  return (
    <>
      <link rel="stylesheet" href="/app/panel.css" />
      <div ref={host} />
      {error && <p role="alert">{error}</p>}
    </>
  );
}

export function useI18n() {
  const preferences = useContext(PreferencesContext);
  if (!preferences) {
    throw new Error("Preferences provider missing");
  }

  const { locale } = preferences;
  const t = (text: string, values: Record<string, string | number> = {}) => {
    let translated =
      locale === "en" ? (english[text] ?? text) : (germanErrors[text] ?? text);
    const modelFailure = "provider did not complete the response";
    if (
      locale === "de" &&
      text.startsWith(modelFailure) &&
      !germanErrors[text]
    ) {
      translated = `Die Modellanfrage ist fehlgeschlagen${text.slice(modelFailure.length)}`;
    }

    const gitFailure = /^Git provider returned HTTP (\d+):\s*(.*)$/.exec(text);
    if (locale === "de" && gitFailure) {
      const status = Number(gitFailure[1]);
      const recovery =
        status === 401
          ? "Die Git-Anmeldung ist nicht mehr gültig. Das Konto erneut verbinden."
          : status === 403
            ? "Der Git-Dienst verweigert den Zugriff. Konto- und Organisationsberechtigungen prüfen."
            : status === 429
              ? "Der Git-Dienst begrenzt gerade die Anfragen. Kurz warten und erneut versuchen."
              : "Die Anfrage an den Git-Dienst ist fehlgeschlagen. Erneut versuchen.";
      translated = `${recovery} (HTTP ${status}) ${gitFailure[2]}`;
    }

    for (const [key, value] of Object.entries(values))
      translated = translated.replaceAll(`{${key}}`, String(value));

    return translated;
  };

  return {
    ...preferences,
    t,
    numberLocale: locale === "de" ? "de-DE" : "en-US",
  };
}
