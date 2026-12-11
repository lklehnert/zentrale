import katex from "katex";
import { memo } from "react";
import "katex/dist/katex.min.css";

export const MessageMath = memo(function MessageMath({
  source,
}: {
  source: string;
}) {
  const displayMode = source.startsWith("$$") || source.startsWith("\\[");
  const delimiterLength = displayMode || source.startsWith("\\(") ? 2 : 1;
  const className = displayMode
    ? "block overflow-x-auto [&>.katex-display]:min-w-max"
    : undefined;

  try {
    const html = katex.renderToString(
      source.slice(delimiterLength, -delimiterLength),
      {
        displayMode,
        trust: false,
        maxSize: 32,
        maxExpand: 1000,
      },
    );
    return (
      <span className={className} dangerouslySetInnerHTML={{ __html: html }} />
    );
  } catch {
    return <span className={className}>{source}</span>;
  }
});
