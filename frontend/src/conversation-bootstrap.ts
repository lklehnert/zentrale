import {
  compactAgentFields,
  transcriptFields,
  type Transcript,
} from "./agent-transcript";
import type { Agent, ModelDefaults, Project } from "./generated";
import { projectOperationFields } from "./project-operation";

// One authenticated request also selects the default main agent server-side.
// No job output, approvals, notes, provider catalog or usage aggregate belongs
// on the first-paint critical path. Pagination continues using recentMessages.
export const conversationBootstrapQuery = `query($projectId:String!, $agentId:String) {
  conversationBootstrap(projectId:$projectId, agentId:$agentId) {
    project { id name emoji archived archivePending ownerId permission directory managedWorkspace machineIds poolIds commitName commitEmail gitConnectionId repositoryId repositoryName repositorySshUrl repositorySshKeyId repositoryCheckoutPaths ${projectOperationFields} }
    agents { ${compactAgentFields} }
    ${transcriptFields}
    modelDefaults { main { providerId modelId reasoningLevel } approver { providerId modelId reasoningLevel } }
  }
}`;

export type ConversationBootstrap = Pick<
  Transcript,
  "messages" | "goal" | "agentInputs" | "agentRunState" | "questions" | "jobs"
> & {
  project: Project;
  agents: Agent[];
  agent: Agent | null;
  modelDefaults: ModelDefaults;
};

export function bootstrapTranscript(
  value: ConversationBootstrap,
): Transcript | undefined {
  return value.agent ? { ...value, agent: value.agent } : undefined;
}
