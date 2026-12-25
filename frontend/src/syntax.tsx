import { Fragment, lazy, Suspense } from "react";

export type SyntaxToken = { text: string; className?: string };

function loadHighlighter() {
  return import("./syntax-highlight").catch(() => {
    window.dispatchEvent(new Event("zentrale:asset-load-error"));
    return null;
  });
}

const HighlightedSource = lazy(async () => ({
  default: (await loadHighlighter())?.HighlightedSource ?? PlainSource,
}));

function PlainSource({ text }: { text: string }) {
  return text;
}

export function SyntaxTokens({ tokens }: { tokens: SyntaxToken[] }) {
  return tokens.map((token, index) =>
    token.className ? (
      <span key={index} className={token.className}>
        {token.text}
      </span>
    ) : (
      <Fragment key={index}>{token.text}</Fragment>
    ),
  );
}

// Code remains readable while the optional highlighter loads.
export function SourceCode({
  text,
  language,
  startLine,
}: {
  text: string;
  language: string;
  startLine?: number;
}) {
  return (
    <Suspense fallback={text}>
      <HighlightedSource
        text={text}
        language={language}
        startLine={startLine}
      />
    </Suspense>
  );
}
