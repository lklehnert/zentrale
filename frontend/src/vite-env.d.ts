/// <reference types="vite/client" />

// The package exports this CSS alias without a .css suffix.
declare module "@wterm/dom/css";

declare module "monaco-editor/languages/features/json/tokenization" {
  import type { languages } from "monaco-editor/editor/editor.api";
  export function createTokenizationSupport(
    supportComments: boolean,
  ): languages.TokensProvider;
}
