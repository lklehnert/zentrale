import { isPreviewImage } from "./attachments";
import { languageFor } from "./syntax-language";

export type PreviewType = "pdf" | "markdown" | "text" | "image";

export function previewType(
  path: string,
  mimeType?: string,
): PreviewType | undefined {
  const name = path.split("/").at(-1)?.toLowerCase() ?? "";
  // The attachment image endpoint only serves verified raster images.
  if (
    mimeType === undefined
      ? /\.(?:png|jpe?g|gif|webp)$/.test(name)
      : isPreviewImage(mimeType)
  )
    return "image";
  if (name.endsWith(".pdf") || mimeType === "application/pdf") return "pdf";
  if (/\.(?:md|markdown|mdown)$/.test(name)) return "markdown";
  if (
    mimeType?.startsWith("text/") ||
    /\.(?:txt|log|csv|tsv|jsonl|tex|rst)$/.test(name) ||
    /^(?:readme|license|dockerfile)$/.test(name) ||
    languageFor(name)
  )
    return "text";
}
