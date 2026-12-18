import {
  File,
  FileArchive,
  FileCode,
  FileCog,
  FileImage,
  FileSpreadsheet,
  FileText,
  Terminal,
} from "lucide-react";

import { languageFor } from "./syntax-language";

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

export function ChangeFileIcon({ path }: { path: string }) {
  const filename = path.slice(path.lastIndexOf("/") + 1).toLowerCase();
  const extension = filename.split(".").at(-1);
  const language = extension === "tex" ? "latex" : languageFor(path);
  const mark = language ? languageMarks[language] : undefined;
  if (mark) {
    const [label, tone] = mark;
    return (
      <span
        aria-hidden="true"
        className={`grid size-4 shrink-0 place-items-center rounded bg-current/10 font-mono text-[8px] leading-none font-bold ${tone}`}
      >
        {label}
      </span>
    );
  }

  let Glyph = File;
  let tone = "text-muted";
  if (language === "markdown" || /\.(txt|pdf|bib)$/.test(filename)) {
    Glyph = FileText;
    tone = "text-accent";
  } else if (/\.(csv|tsv|xlsx|ods)$/.test(filename)) {
    Glyph = FileSpreadsheet;
    tone = "text-emerald-700 dark:text-emerald-300";
  } else if (/\.(svg|png|jpe?g|gif|webp|ico|avif)$/.test(filename)) {
    Glyph = FileImage;
    tone = "text-violet-700 dark:text-violet-300";
  } else if (/\.(zip|tar|gz|bz2|xz|7z)$/.test(filename)) {
    Glyph = FileArchive;
  } else if (language === "bash" || language === "makefile") {
    Glyph = Terminal;
  } else if (
    filename === ".gitignore" ||
    filename === ".gitattributes" ||
    language === "ini" ||
    language === "yaml"
  ) {
    Glyph = FileCog;
  } else if (language) {
    Glyph = FileCode;
    tone = "text-accent";
  }

  return (
    <Glyph
      aria-hidden="true"
      strokeWidth={1.75}
      className={`size-4 shrink-0 ${tone}`}
    />
  );
}
