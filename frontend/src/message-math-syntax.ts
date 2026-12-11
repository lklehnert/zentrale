import type { Extension } from "mdast-util-from-markdown";
import {
  asciiDigit,
  markdownLineEnding,
  markdownLineEndingOrSpace,
} from "micromark-util-character";
import { codes } from "micromark-util-symbol";
import type { Code, Construct, State } from "micromark-util-types";
import type {} from "remark-parse";
import type { Plugin } from "unified";

export const mathClass = "zentrale-math";

// Register before Markdown's escape handling so TeX keeps its backslashes,
// braces and underscores. Code spans and fences still consume their own text.
const math: Construct = {
  tokenize(effects, ok, nok) {
    let display = false;
    let latexCloser: number | undefined;
    let braces = 0;
    let hasContent = false;
    let length = 0;
    let dataOpen = false;
    const context = this;

    const start: State = (code) => {
      effects.enter("texMath");
      effects.consume(code);
      return code === codes.backslash ? openLatex : openDollars;
    };

    const openLatex: State = (code) => {
      if (code !== codes.leftParenthesis && code !== codes.leftSquareBracket) {
        return nok(code);
      }
      display = code === codes.leftSquareBracket;
      latexCloser = display ? codes.rightSquareBracket : codes.rightParenthesis;
      effects.consume(code);
      return body;
    };

    const openDollars: State = (code) => {
      if (code === codes.dollarSign) {
        display = true;
        effects.consume(code);
        return body;
      }
      return markdownLineEndingOrSpace(code) ? nok(code) : body(code);
    };

    const body: State = (code) => {
      if (
        code === codes.eof ||
        length++ >= 8192 ||
        (!display && markdownLineEnding(code))
      ) {
        return nok(code);
      }
      if (markdownLineEnding(code)) {
        endData();
        // Micromark uses a separate token to split each source line.
        effects.enter("texMathBreak");
        effects.consume(code);
        effects.exit("texMathBreak");
        return body;
      }
      if (code === codes.backslash) {
        consumeData(code);
        return afterBackslash;
      }
      if (
        code === codes.dollarSign &&
        latexCloser === undefined &&
        braces === 0
      ) {
        if (
          !hasContent ||
          (!display && markdownLineEndingOrSpace(context.previous))
        ) {
          return nok(code);
        }
        consumeMarker(code);
        return display ? closeDisplayDollars : closeInlineDollar;
      }
      if (code === codes.leftCurlyBrace) braces++;
      if (code === codes.rightCurlyBrace && braces > 0) braces--;
      if (!markdownLineEndingOrSpace(code)) hasContent = true;
      consumeData(code);
      return body;
    };

    const afterBackslash: State = (code) => {
      if (code === latexCloser && braces === 0 && hasContent) {
        consumeMarker(code);
        return finish;
      }
      if (code === codes.eof || markdownLineEnding(code)) return body(code);
      hasContent = true;
      consumeData(code);
      return body;
    };

    const closeDisplayDollars: State = (code) => {
      if (code !== codes.dollarSign) return body(code);
      consumeMarker(code);
      return finish;
    };

    const closeInlineDollar: State = (code) =>
      // A delimiter before a digit would turn a pair of prices into math.
      asciiDigit(code) || code === codes.dollarSign ? nok(code) : finish(code);

    function consumeData(code: Code) {
      if (!dataOpen) {
        effects.enter("texMathData");
        dataOpen = true;
      }
      effects.consume(code);
    }

    function endData() {
      if (dataOpen) {
        effects.exit("texMathData");
        dataOpen = false;
      }
    }

    function consumeMarker(code: Code) {
      endData();
      effects.enter("texMathMarker");
      effects.consume(code);
      effects.exit("texMathMarker");
    }

    const finish: State = (code) => {
      effects.exit("texMath");
      return ok(code);
    };

    return start;
  },
};

const fromMarkdown: Extension = {
  enter: {
    texMath(token) {
      this.enter({ type: "inlineCode", value: "" }, token);
    },
  },
  exit: {
    texMath(token) {
      const node = this.stack.at(-1);
      if (node?.type !== "inlineCode") return;
      node.value = this.sliceSerialize(token);
      node.data = {
        hName: "span",
        hProperties: { className: [mathClass] },
        hChildren: [{ type: "text", value: node.value }],
      };
      this.exit(token);
    },
  },
};

export const remarkMessageMath: Plugin = function () {
  const data = this.data();
  (data.micromarkExtensions ??= []).push({
    text: { [codes.backslash]: math, [codes.dollarSign]: math },
  });
  (data.fromMarkdownExtensions ??= []).push(fromMarkdown);
};

declare module "micromark-util-types" {
  interface TokenTypeMap {
    texMath: "texMath";
    texMathBreak: "texMathBreak";
    texMathData: "texMathData";
    texMathMarker: "texMathMarker";
  }
}
