import { useState } from "react";
import { RustDialog } from "./rust-dialog";
import { RustView } from "./rust-view";
import type { LanguageModel, Provider } from "./generated";
import type { ModelSelection as ModelChoice } from "./model-selection";

export type CatalogModel = Pick<
  LanguageModel,
  "id" | "name" | "providerId" | "contextWindow" | "reasoningLevels"
>;
export function ModelChooser({
  title,
  providers,
  value,
  role = "main",
  projectId,
  onChange,
  onClose,
}: {
  title: string;
  providers: Pick<Provider, "id" | "name">[];
  value: ModelChoice;
  role?: "main" | "approver";
  projectId?: string;
  onChange: (choice: ModelChoice, model: CatalogModel) => void;
  onClose: () => void;
}) {
  return (
    <RustDialog
      mode="model-choice"
      value={{ title, providers, current: value, role, projectId }}
      onClose={(result) => {
        if (result) {
          const {
            choice,
            model,
          }: { choice: ModelChoice; model: CatalogModel } = JSON.parse(result);
          onChange(choice, model);
        }
        onClose();
      }}
    />
  );
}

export function ProviderModels({ provider }: { provider: Provider }) {
  const [editing, edit] = useState<LanguageModel>();
  return (
    <>
      <RustView
        view="ModelBrowser"
        source={JSON.stringify({ id: provider.id, kind: provider.kind })}
        edit={(model) => edit(JSON.parse(model))}
      />
      {editing && (
        <RustDialog
          mode="metadata"
          value={editing}
          onClose={() => edit(undefined)}
        />
      )}
    </>
  );
}
