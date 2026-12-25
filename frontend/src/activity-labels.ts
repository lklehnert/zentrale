import { record, structured } from "./agent-activity";

import names from "../../crates/transcript/src/activity/tools.json" with { type: "json" };

const toolLabels = new Map(
  Object.entries(names).flatMap(([aliases, [label]]) =>
    aliases.split(" ").map((alias) => [alias, label] as const),
  ),
);

export function knownToolLabel(name: string, input?: unknown) {
  const tool = name
    .replace(/^(?:functions|multi_agent_v[12])\.(?=\w)/, "")
    .replace(
      /^mcp__(?:fileshares|github|huggingface|ssh|workspace)(?:__|\.)/,
      "",
    );
  if (tool === "write_stdin" && input !== undefined) {
    const args = record(structured(input));
    if (!args.chars && !args.eof) return toolLabels.get("poll_stdin");
  }
  return toolLabels.get(tool);
}

export function toolLabel(
  t: (label: string, values?: Record<string, string>) => string,
  name: string,
  input?: unknown,
) {
  const label = knownToolLabel(name, input);
  if (label) return t(label);
  return name
    ? t("Werkzeug · {name}", { name: name.replace(/_+/g, " ") })
    : t("Werkzeug");
}
