import { useI18n } from "./preferences";

type TaskSource = {
  url: string;
  title: string;
  description: string;
};

export function TaskSources({
  sources,
}: {
  sources: Array<TaskSource | null> | null | undefined;
}) {
  const { t } = useI18n();
  return sources?.map((source) => {
    if (!source) return null;
    return (
      <section
        key={source.url}
        aria-label={t("GitHub-Quelle")}
        className="space-y-2 rounded-xl border border-border bg-surface px-4 py-3"
      >
        <p className="text-xs font-medium text-muted">
          {t("GitHub-Quelle")} · {t("Externer Kontext · keine Freigabe")}
        </p>
        <a
          href={source.url}
          target="_blank"
          rel="noopener noreferrer"
          className="block break-all font-medium underline"
        >
          {source.title}
        </a>
        {source.description && (
          <p className="max-h-40 overflow-auto whitespace-pre-wrap break-words text-sm text-muted">
            {source.description}
          </p>
        )}
      </section>
    );
  });
}
