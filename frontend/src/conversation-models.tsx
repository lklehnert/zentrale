import { Link, Tabs } from "@heroui/react";
import { useAPI, useQuery } from "./api";
import { ChatModelSelect, chatModelFields } from "./chat-model-select";
import type { ModelChoice, ModelProvider } from "./generated";
import { PresetSelect } from "./model-presets";
import type { ModelSelection, ModelSelections } from "./model-selection";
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
  const { data, error, loading } = useQuery<{
    conversationModels: ModelSelections & { main: ModelChoice };
    conversationModelPresets?: ModelChoice[] | null;
    modelProviders: ModelProvider[];
  }>(shortChat ? chatModelQuery : projectModelQuery, { agentId, projectId });
  const roles = ["main", "approver"] as const;
  const providers = data?.modelProviders ?? [];
  const privateProviders = providers.filter((provider) => provider.personal);

  function picker(role: (typeof roles)[number]) {
    if (!data) return null;

    const choice = data.conversationModels[role];
    const presets = data.conversationModelPresets;
    const selectModel = async (choice: ModelSelection) => {
      await api.mutate(changeModel, { agentId, role, choice });
    };

    if (presets) {
      return (
        <>
          {shortChat && role === "main" ? (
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
                role={role}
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
        role={role}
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
          shortChat ? (
            picker("main")
          ) : (
            <Tabs variant="secondary" align="start" className="gap-4">
              <Tabs.ListContainer>
                <Tabs.List aria-label={t("Modelle der Unterhaltung")}>
                  {roles.map((role) => (
                    <Tabs.Tab key={role} id={role} className="min-h-11">
                      {t(role === "main" ? "Hauptagent" : "Auto-Approver")}
                      <Tabs.Indicator />
                    </Tabs.Tab>
                  ))}
                </Tabs.List>
              </Tabs.ListContainer>
              {roles.map((role) => (
                <Tabs.Panel key={role} id={role} className="space-y-4 p-0">
                  {picker(role)}
                </Tabs.Panel>
              ))}
            </Tabs>
          )
        ) : (
          <p className="text-sm text-muted">
            {t("Zuerst einen Provider verbinden und seine Modelle laden.")}{" "}
            <Link href="#/providers" onPress={onClose}>
              {t("Provider konfigurieren")}
            </Link>
          </p>
        ))}
    </Inspect>
  );
}
