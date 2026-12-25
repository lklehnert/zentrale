import { Fragment, useMemo } from "react";

import { SyntaxTokens } from "./syntax";
import { languageFor } from "./syntax-language";
import { sourceLines } from "./syntax-tokens";

export function HighlightedSource({
  text,
  language,
  startLine = 1,
}: {
  text: string;
  language: string;
  startLine?: number;
}) {
  const lines = useMemo(
    () => sourceLines(text, languageFor(language, text, startLine)),
    [text, language, startLine],
  );
  return (
    <span className="syntax-highlight">
      {lines.map((tokens, index) => (
        <Fragment key={index}>
          <SyntaxTokens tokens={tokens} />
          {index < lines.length - 1 ? "\n" : ""}
        </Fragment>
      ))}
    </span>
  );
}
