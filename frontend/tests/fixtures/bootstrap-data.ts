import { agent, agents, config, project } from "./visual-data";

// Keep fixture content identical across the legacy core query, the compact
// first-paint bootstrap, and the on-demand conversation usage query.
export function isTranscriptQuery(query: string) {
  return (
    query.includes("conversation(id:") ||
    query.includes("recentMessages") ||
    query.includes("usageSummary(")
  );
}

export function selectedAgentId(
  variables: Record<string, unknown>,
  fallback = agent.id,
) {
  return variables.id || variables.agentId || fallback;
}

export function bootstrapData(
  query: string,
  data: unknown,
  navigation: { project?: unknown; agents?: unknown[] } = {},
) {
  const core = data as Record<string, unknown>;
  if (!query.includes("conversation(id:")) {
    if (query.includes("usageSummary(") && !query.includes("recentMessages")) {
      return {
        usageSummary: core.usageSummary,
      };
    }
    return data;
  }
  const legacy = Boolean(
    (core.agent as { projectId?: string } | undefined)?.projectId ||
    navigation.project,
  );
  return {
    conversation: {
      workspace: legacy ? (navigation.project ?? project) : null,
      related: legacy ? (navigation.agents ?? agents) : [],
      permission: core.permission ?? "owner",
      archived: core.archived ?? false,
      agent: core.agent ?? null,
      messages: core.messages ?? [],
      goal: core.goal ?? null,
      agentInputs: core.agentInputs ?? [],
      agentRunState: core.agentRunState ?? null,
      questions: core.questions ?? [],
      jobs: ((core.jobs ?? []) as Array<Record<string, unknown>>)
        .filter((job) => job.status === "running")
        .slice(0, 100)
        .map(({ output: _output, ...job }) => ({
          ...job,
          timeoutMs: job.timeoutMs ?? 0,
        })),
      modelDefaults: config.modelDefaults,
      machineName: config.machines[0]?.name ?? "",
      sandboxMode: config.machines[0]?.sandbox ?? "",
      sandboxStatus:
        ((core.sandboxStatuses ?? []) as Array<Record<string, unknown>>).find(
          (status) =>
            status.machineId ===
            (core.agent as Record<string, unknown> | undefined)?.machineId,
        ) ?? null,
    },
  };
}
