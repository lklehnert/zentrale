import { Button, Link } from "@heroui/react";
import { useState } from "react";
import { useAPI, useQuery } from "./api";
import { ChatModelSelect, chatModelFields } from "./chat-model-select";
import type { ModelChoice, ModelProvider } from "./generated";
import { emptyChoice, PresetSelect } from "./model-presets";
import type { ModelSelection } from "./model-selection";
import { modelSelectionKey } from "./model-selection";
import { ModelChoiceForm } from "./models";
import { useI18n } from "./preferences";
import { Failure, Inspect, Loading, useAction } from "./ui";

const projectModelQuery = `query($agentId:String!,$projectId:String!) {
  conversationModels(agentId:$agentId) {
    main { providerId modelId reasoningLevel }
    approver { providerId modelId reasoningLevel }
  }
  conversationModelPresets(agentId:$agentId) { providerId modelId reasoningLevel }
  modelProviders(projectId:$projectId,includePersonal:true) { id name personal }
}`;

const chatModelQuery = `query($agentId:String!,$projectId:String!) {
  conversationModels(agentId:$agentId) { main { ${chatModelFields} } }
  conversationModelPresets(agentId:$agentId) { ${chatModelFields} }
  modelProviders(projectId:$projectId,includePersonal:true) { id name personal }
}`;

const changeModel =
  "mutation($agentId:String!,$role:String!,$choice:ModelChoiceInput!){setConversationModel(agentId:$agentId,role:$role,choice:$choice)}";

export function ConversationModelDialog({
  agentId,
  projectId = "",
  shortChat = false,
  onClose,
}: {
  agentId: string;
  projectId?: string;
  shortChat?: boolean;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const api = useAPI();
  const action = useAction();
  const [reviewerOpen, setReviewerOpen] = useState(false);
  const { data, error, loading } = useQuery<{
    conversationModels: { main: ModelChoice; approver?: ModelChoice };
    conversationModelPresets?: ModelChoice[] | null;
    modelProviders: ModelProvider[];
  }>(shortChat ? chatModelQuery : projectModelQuery, { agentId, projectId });
  const providers = data?.modelProviders ?? [];
  const privateProviders = providers.filter((provider) => provider.personal);
  const reviewerProviders = providers.filter(
    (provider) => provider.id === data?.conversationModels.main.providerId,
  );
  const reviewer = data?.conversationModels.approver ?? emptyChoice;
  const setReviewer = async (choice: ModelSelection) =>
    api.mutate(changeModel, { agentId, role: "approver", choice });

  function picker() {
    if (!data) return null;

    const choice = data.conversationModels.main;
    const presets = data.conversationModelPresets;
    const selectModel = async (choice: ModelSelection) => {
      await api.mutate(changeModel, { agentId, role: "main", choice });
    };

    if (presets) {
      return (
        <>
          {shortChat ? (
            <ChatModelSelect
              value={data.conversationModels.main}
              presets={
                choice.modelId &&
                !presets.some(
                  (preset) =>
                    modelSelectionKey(preset) === modelSelectionKey(choice),
                )
                  ? [data.conversationModels.main, ...presets]
                  : presets
              }
              disabled={action.busy}
              onChange={(choice) => action.run(() => selectModel(choice))}
            />
          ) : presets.length ? (
            <PresetSelect
              label={t("Modell")}
              placeholder={t("Modell auswählen")}
              value={choice}
              presets={presets}
              providers={providers}
              disabled={action.busy}
              allowEmpty={false}
              onChange={(choice) => action.run(() => selectModel(choice))}
            />
          ) : (
            <p className="text-sm text-muted">
              {t("Keine Modelle freigegeben.")}
            </p>
          )}
          {privateProviders.length > 0 && (
            <details className="space-y-3">
              <summary className="cursor-pointer text-sm">
                {t("Persönliches Modell")}
              </summary>
              <ModelChoiceForm
                providers={privateProviders}
                value={choice}
                role="main"
                projectId={projectId}
                onApply={selectModel}
              />
            </details>
          )}
        </>
      );
    }

    return (
      <ModelChoiceForm
        providers={providers}
        role="main"
        value={choice}
        projectId={projectId}
        onApply={selectModel}
      />
    );
  }

  return (
    <Inspect
      title={t("Modelle der Unterhaltung")}
      onClose={onClose}
      placement="top"
    >
      <Failure
        message={error || action.error}
        onRetry={error ? () => api.refresh() : undefined}
      />
      {loading && <Loading />}
      {data &&
        (data.conversationModelPresets || providers.length ? (
          picker()
        ) : (
          <p className="text-sm text-muted">
            {t("Zuerst einen Provider verbinden und seine Modelle laden.")}{" "}
            <Link href="#/providers" onPress={onClose}>
              {t("Provider konfigurieren")}
            </Link>
          </p>
        ))}
      {!shortChat && reviewerProviders.length > 0 && (
        <details
          className="space-y-3"
          onToggle={(event) => setReviewerOpen(event.currentTarget.open)}
        >
          <summary className="cursor-pointer text-sm">
            {t("Codex-Prüfmodell")} · {reviewer.modelId || t("Codex-Standard")}
          </summary>
          <p className="text-sm text-muted">
            {t("Das Prüfmodell verwendet dieselbe Provider-Verbindung.")}
          </p>
          {reviewerOpen && (
            <ModelChoiceForm
              key={reviewerProviders[0].id}
              providers={reviewerProviders}
              role="approver"
              showReasoning={false}
              value={reviewer}
              projectId={projectId}
              onApply={async (choice) => {
                await setReviewer(choice);
              }}
            />
          )}
          {reviewer.modelId && (
            <Button
              variant="ghost"
              isDisabled={action.busy}
              onPress={() => action.run(() => setReviewer(emptyChoice))}
            >
              {t("Codex-Standard verwenden")}
            </Button>
          )}
        </details>
      )}
    </Inspect>
  );
}
