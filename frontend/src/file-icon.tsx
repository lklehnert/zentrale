import {
  File,
  FileArchive,
  FileBraces,
  FileCode,
  FileCog,
  FileImage,
  FileMusic,
  FilePlay,
  FileSpreadsheet,
  FileText,
  FileType,
  ClipboardList,
  NotebookText,
  Presentation,
  Terminal,
} from "lucide-react";

import { languageFor } from "./syntax-language";
import { usePreviewType } from "./file-preview-type";

const languageMarks: Record<string, [string, string]> = {
  python: ["Py", "text-blue-700 dark:text-blue-300"],
  javascript: ["JS", "text-amber-700 dark:text-amber-300"],
  typescript: ["TS", "text-sky-700 dark:text-sky-300"],
  go: ["Go", "text-cyan-700 dark:text-cyan-300"],
  rust: ["Rs", "text-orange-700 dark:text-orange-300"],
  latex: ["TeX", "text-teal-700 dark:text-teal-300"],
  java: ["Ja", "text-orange-700 dark:text-orange-300"],
  kotlin: ["Kt", "text-violet-700 dark:text-violet-300"],
  c: ["C", "text-blue-700 dark:text-blue-300"],
  cpp: ["C++", "text-blue-700 dark:text-blue-300"],
  csharp: ["C#", "text-violet-700 dark:text-violet-300"],
  ruby: ["Rb", "text-rose-700 dark:text-rose-300"],
  php: ["PHP", "text-indigo-700 dark:text-indigo-300"],
  swift: ["Sw", "text-orange-700 dark:text-orange-300"],
};

export function FileIcon({
  path,
  tile = false,
}: {
  path: string;
  tile?: boolean;
}) {
  const filename = path.slice(path.lastIndexOf("/") + 1).toLowerCase();
  const extension = filename.split(".").at(-1);
  const language = extension === "tex" ? "latex" : languageFor(path);
  const preview = usePreviewType(filename);
  const mark = language ? languageMarks[language] : undefined;
  if (mark) {
    const [label, tone] = mark;
    return (
      <span
        aria-hidden="true"
        className={`grid shrink-0 place-items-center bg-current/10 font-mono leading-none font-bold ${tile ? "size-11 rounded-lg text-base" : "size-4 rounded text-[8px]"} ${tone}`}
      >
        {label}
      </span>
    );
  }

  let Glyph = File;
  let tone = "text-muted";
  if (preview === "gaeb") {
    Glyph = ClipboardList;
    tone = "text-teal-700 dark:text-teal-300";
  } else if (extension === "pdf") {
    Glyph = FileText;
    tone = "text-rose-700 dark:text-rose-300";
  } else if (/\.(docx?|odt|rtf)$/.test(filename)) {
    Glyph = FileType;
    tone = "text-blue-700 dark:text-blue-300";
  } else if (language === "markdown" || /\.(markdown|mdown)$/.test(filename)) {
    Glyph = NotebookText;
    tone = "text-indigo-700 dark:text-indigo-300";
  } else if (/\.(txt|bib|log)$/.test(filename)) {
    Glyph = FileText;
    tone = "text-sky-700 dark:text-sky-300";
  } else if (/\.(json|jsonc|jsonl)$/.test(filename)) {
    Glyph = FileBraces;
    tone = "text-amber-700 dark:text-amber-300";
  } else if (/\.(csv|tsv|xlsx?|ods)$/.test(filename)) {
    Glyph = FileSpreadsheet;
    tone = "text-emerald-700 dark:text-emerald-300";
  } else if (/\.(pptx?|odp)$/.test(filename)) {
    Glyph = Presentation;
    tone = "text-orange-700 dark:text-orange-300";
  } else if (/\.(svg|png|jpe?g|gif|webp|ico|avif)$/.test(filename)) {
    Glyph = FileImage;
    tone = "text-violet-700 dark:text-violet-300";
  } else if (/\.(zip|tar|gz|tgz|bz2|xz|7z|rar)$/.test(filename)) {
    Glyph = FileArchive;
    tone = "text-amber-700 dark:text-amber-300";
  } else if (/\.(mp3|wav|flac|ogg|m4a)$/.test(filename)) {
    Glyph = FileMusic;
    tone = "text-fuchsia-700 dark:text-fuchsia-300";
  } else if (/\.(mp4|webm|mov|avi|mkv)$/.test(filename)) {
    Glyph = FilePlay;
    tone = "text-violet-700 dark:text-violet-300";
  } else if (language === "bash" || language === "makefile") {
    Glyph = Terminal;
    tone = "text-teal-700 dark:text-teal-300";
  } else if (
    filename === ".gitignore" ||
    filename === ".gitattributes" ||
    language === "ini" ||
    language === "yaml"
  ) {
    Glyph = FileCog;
    tone = "text-slate-600 dark:text-slate-300";
  } else if (language) {
    Glyph = FileCode;
    tone = "text-blue-700 dark:text-blue-300";
  }

  return (
    <Glyph
      aria-hidden="true"
      strokeWidth={1.75}
      className={`shrink-0 ${tile ? "size-11 rounded-lg bg-current/10 p-2.5" : "size-4"} ${tone}`}
    />
  );
}
