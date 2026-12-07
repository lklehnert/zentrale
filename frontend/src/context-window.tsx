import { useQuery } from "./api";
import type { UsageSummary } from "./generated";
import { useI18n } from "./preferences";
import { CostSummary } from "./usage-summary";

export function ContextDetails({
  agentId,
  tokens,
  limit,
}: {
  agentId?: string;
  tokens?: number;
  limit?: number | null;
}) {
  const { t, numberLocale } = useI18n();
  const used = Math.max(0, tokens ?? 0);
  const fraction = limit ? Math.min(1, used / limit) : 0;
  const percent = new Intl.NumberFormat(numberLocale, {
    style: "percent",
    maximumFractionDigits: 1,
  }).format(fraction);

  return (
    <div className="space-y-3 text-sm">
      {limit ? (
        <>
          <div
            className="h-1.5 overflow-hidden rounded-full bg-default"
            aria-hidden="true"
          >
            <div
              className="h-full rounded-full bg-accent"
              style={{ width: `${fraction * 100}%` }}
            />
          </div>
          <dl className="grid grid-cols-[1fr_auto] gap-x-4 gap-y-1 tabular-nums">
            <dt className="text-muted">{t("Belegt (ca.)")}</dt>
            <dd className="text-end">
              {used.toLocaleString(numberLocale)} · {percent}
            </dd>
            <dt className="text-muted">{t("Freie Tokens (ca.)")}</dt>
            <dd className="text-end">
              {Math.max(0, limit - used).toLocaleString(numberLocale)}
            </dd>
            <dt className="text-muted">{t("Limit (Tokens)")}</dt>
            <dd className="text-end">{limit.toLocaleString(numberLocale)}</dd>
          </dl>
        </>
      ) : (
        <p className="text-muted">
          {t("Für dieses Modell ist keine Kontextgröße bekannt.")}
        </p>
      )}
      <p className="text-xs text-muted">
        {t("Der Kontext wird bei Bedarf automatisch verdichtet.")}
      </p>
      {agentId && <ConversationUsage agentId={agentId} />}
    </div>
  );
}

function ConversationUsage({ agentId }: { agentId: string }) {
  const { data } = useQuery<{ usageSummary: UsageSummary | null }>(
    `query($id:String!) {
      usageSummary(agentId:$id) {
        inputTokens outputTokens cacheInputTokens cacheReadTokens cacheWriteTokens
        unknownTokenCounts unknownCacheWrites realCost fictionalCost estimated unknownPrices requestCount
      }
    }`,
    { id: agentId },
  );

  const totals = data?.usageSummary;
  return totals ? (
    <div className="border-t border-border pt-2">
      <CostSummary totals={totals} agentId={agentId} />
    </div>
  ) : null;
}
