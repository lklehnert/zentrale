import { useCallback, useEffect, useRef, useState } from "react";

export type Batch<T> = { items: T[]; hasMore: boolean; showMore: () => void };

export function useBatch<T>(
  items: T[],
  filterKey = "",
  batchSize = 12,
): Batch<T> {
  const [visibleCount, setVisibleCount] = useState(batchSize);

  useEffect(() => setVisibleCount(batchSize), [filterKey, batchSize]);

  // Keep the observer attached during unrelated transcript updates. Rearm
  // it when a new page is rendered, even if the boundary stays visible.
  const showMore = useCallback(
    () => setVisibleCount(visibleCount + batchSize),
    [visibleCount, batchSize],
  );

  return {
    items: items.slice(0, visibleCount),
    hasMore: visibleCount < items.length,
    showMore,
  };
}

export function MoreButton({
  batch,
}: {
  batch: { hasMore: boolean; showMore: () => void };
}) {
  const sentinel = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!batch.hasMore || !sentinel.current) return;
    let requested = false;
    const observer = new IntersectionObserver(
      (entries) => {
        if (!requested && entries.some((entry) => entry.isIntersecting)) {
          requested = true;
          batch.showMore();
        }
      },
      { rootMargin: "100px" },
    );
    observer.observe(sentinel.current);
    return () => observer.disconnect();
  }, [batch.hasMore, batch.showMore]);
  if (!batch.hasMore) {
    return null;
  }

  // Measure just inside the last rendered item. An animating disclosure can
  // clip a marker placed exactly at the lower edge of its content.
  return (
    <div
      ref={sentinel}
      aria-hidden="true"
      className="relative -top-1 h-px pointer-events-none"
    />
  );
}
