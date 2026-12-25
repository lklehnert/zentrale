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
export const conversationQuery = `query($projectId:String!, $agentId:String) {
  conversation(id:$agentId, legacy:$projectId) {
    permission archived
    workspace { id name emoji archived archivePending ownerId permission directory managedWorkspace machineIds poolIds commitName commitEmail gitConnectionId repositoryId repositoryName repositorySshUrl repositorySshKeyId repositoryCheckoutPaths ${projectOperationFields} }
    related { ${compactAgentFields} }
    ${transcriptFields}
    modelDefaults { main { providerId modelId reasoningLevel } approver { providerId modelId reasoningLevel } }
  }
}`;

export type ConversationSnapshot = Pick<
  Transcript,
  "messages" | "goal" | "agentInputs" | "agentRunState" | "questions" | "jobs"
> & {
  workspace: Project | null;
  related: Agent[];
  permission: string;
  archived: boolean;
  agent: Agent | null;
  modelDefaults: ModelDefaults | null;
};

export function bootstrapTranscript(
  value: ConversationSnapshot,
): Transcript | undefined {
  return value.agent ? { ...value, agent: value.agent } : undefined;
}
