import type {
  Agent,
  Job,
  Message,
  Question,
  AgentInput,
  AgentRunState,
  Goal,
} from "./generated";

export const compactAgentFields =
  "id name role status parentId approverId projectId providerId modelId machineId error contextStart";

export const messageFields = `id lineageId agentId role content wire callId toolName createdAt
    attachments { id name mimeType size path machineId }
    activities { name arguments content network justification }
    change { id path kind patch added removed truncated notice }
    changes { id path kind patch added removed truncated notice }`;

export const olderMessagesQuery = `query($id:String!, $beforeId:String!) {
  messages: recentMessages(agentId:$id, beforeId:$beforeId) { ${messageFields} }
}`;

export const transcriptFields = `
    agent { ${compactAgentFields} reasoningLevel contextWindow contextTokens taskSources { url title description } }
    messages { ${messageFields} }
    goal { id agentId objective origin status requestedStatus requestReason sourceInputIds revision continuations blockedAttempts blocker reason evidence createdAt updatedAt }
    agentInputs { id agentId projectId text mode status createdAt deliveredAt attachments { id name mimeType size path machineId } }
    agentRunState { agentId phase error repositoryStep repositoryPercent repositoryDetail hostKey { host fingerprint publicKey ownerId repositorySourceId previousFingerprint } }
    questions { id title options mode status answer agentId }
    jobs { id command status error startedAt machineId agentId timeoutMs }`;

export type Transcript = {
  goal?: Goal | null;
  agentInputs?: AgentInput[];
  agentRunState?: AgentRunState;
  agent: Agent;
  messages: Message[];
  questions: Question[];
  jobs: Job[];
};
