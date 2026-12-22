import { isPreviewImage } from "./attachments";
import { languageFor } from "./syntax-language";

export type PreviewType =
  "pdf" | "markdown" | "text" | "code" | "image" | "gaeb";

export function isGaebFile(name: string) {
  return /\.(?:[dpx]8[0-79]|x(?:31|52|93|94|96|97)|gaeb(?:\.xml)?)$/i.test(
    name,
  );
}

export function hasGaebRoot(text: string) {
  const start = text
    .slice(0, 4096)
    .replace(/<!--[\s\S]*?-->|<\?[\s\S]*?\?>/g, "");
  return /^\s*<(?:[\w.-]+:)?GAEB[\s>]/.test(start);
}

// Also recognize source files outside the chat highlighter's language set.
const sourceFile =
  /\.(?:asm|bat|bicep|clj|cljs|cmd|coffee|csx|cxx|dart|dockerfile|exs?|fsx?|hbs|hcl|hh|hs|hxx|jl|jsonl|m|ml|pas|pl|pm|properties|proto|ps1|psm1|pug|rkt|scala|sol|svelte|tcl|tex|tf|tfvars|twig|vb|vue|xhtml|xsl|zig)$/;

const sourceMime =
  /^(?:application|text)\/(?:x-)?(css|html|javascript|json|php|python|ruby|sql|typescript|xml|yaml)(?:;|$)/i;

export function sourceLanguage(name: string, text = "", mimeType?: string) {
  const language = languageFor(name, text);
  if (language && language !== "plaintext") return language;
  if (/^dockerfile(?:\.|$)/i.test(name)) return "dockerfile";
  return mimeType && sourceMime.exec(mimeType)?.[1].toLowerCase();
}

export function previewType(
  path: string,
  mimeType?: string,
): PreviewType | undefined {
  const name = path.split("/").at(-1)?.toLowerCase() ?? "";
  if (
    isGaebFile(name) ||
    mimeType?.split(";")[0].toLowerCase() === "application/vnd.gaeb+xml"
  )
    return "gaeb";
  // The attachment image endpoint only serves verified raster images.
  if (
    mimeType === undefined
      ? /\.(?:png|jpe?g|gif|webp)$/.test(name)
      : isPreviewImage(mimeType)
  )
    return "image";
  if (name.endsWith(".pdf") || mimeType === "application/pdf") return "pdf";
  if (/\.(?:md|markdown|mdown)$/.test(name) || mimeType === "text/markdown")
    return "markdown";
  if (
    sourceLanguage(name, "", mimeType) ||
    sourceFile.test(name) ||
    /^(?:gemfile|rakefile|\.editorconfig|\.git(?:attributes|config|ignore))$/.test(
      name,
    )
  )
    return "code";
  if (
    mimeType?.startsWith("text/") ||
    /\.(?:txt|log|csv|tsv|rst)$/.test(name) ||
    /^(?:readme|license)$/.test(name)
  )
    return "text";
}
