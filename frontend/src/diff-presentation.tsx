export const diffTone = {
  added: "bg-success-soft text-success-soft-foreground",
  removed: "bg-danger-soft text-danger-soft-foreground",
  hunk: "bg-accent/5 text-accent",
  note: "text-muted",
  context: "text-foreground",
};

export function DiffStats({
  added,
  removed,
  compact = false,
}: {
  added: number;
  removed: number;
  compact?: boolean;
}) {
  if (compact) {
    return (
      <span className="inline-flex shrink-0 gap-1.5 font-mono tabular-nums">
        {added > 0 && (
          <span className="text-success-soft-foreground">+{added}</span>
        )}
        {removed > 0 && (
          <span className="text-danger-soft-foreground">−{removed}</span>
        )}
      </span>
    );
  }
  return (
    <span className="inline-flex shrink-0 items-center gap-2">
      <span className={`rounded px-1.5 py-0.5 ${diffTone.added}`}>
        +{added}
      </span>
      <span className={`rounded px-1.5 py-0.5 ${diffTone.removed}`}>
        −{removed}
      </span>
    </span>
  );
}
