import { Button, Tabs } from "@heroui/react";
import { useState } from "react";

import { PERSONAL_RESOURCES, useAPI, useQuery } from "./api";
import { MachineCard } from "./machine-card";
import { RustDialog } from "./rust-dialog";
import { PoolCard } from "./pool-card";
import { ResourceList, useResourcePage } from "./resource-page";
import { useBatch } from "./batches";
import { useI18n } from "./preferences";
import { Editor, Failure, Inspect, Loading, Title } from "./ui";
import { Icon } from "./icons";
import { useSessionUser } from "./session";
import { newResourceId } from "./resource-id";

export function Machines({ personal = false }: { personal?: boolean }) {
  const { t } = useI18n();
  const user = useSessionUser();

  const resource = useResourcePage(personal ? PERSONAL_RESOURCES : undefined);
  const { data, remove } = resource;
  const machines = useBatch(data?.machines ?? []);
  const pools = useBatch(data?.pools ?? []);
  const [editing, setEditing] = useState<{ id?: string } | null>(null);
  const [poolEditor, setPoolEditor] = useState<{ id?: string } | null>(null);
  return (
    <>
      <Title
        description={t(
          "SSH-Zugänge und Ausführungsumgebungen für deine Projekte.",
        )}
        action={
          <Button className="min-h-11" onPress={() => setEditing({})}>
            <Icon name="plus" />
            {t("Maschine hinzufügen")}
          </Button>
        }
      >
        {t(personal ? "Persönliche Fernmaschinen" : "Maschinen")}
      </Title>
      <Failure message={resource.error} onRetry={resource.retry} />
      <Tabs variant="secondary" align="start" className="gap-5">
        <Tabs.ListContainer>
          <Tabs.List aria-label={t("Maschinentyp")}>
            <Tabs.Tab
              className="min-h-11 w-auto shrink-0 whitespace-nowrap"
              id={"single"}
            >
              {t("Fernmaschinen")}
              <Tabs.Indicator />
            </Tabs.Tab>
            <Tabs.Tab
              className="min-h-11 w-auto shrink-0 whitespace-nowrap"
              id={"pools"}
            >
              {"Pools"}
              <Tabs.Indicator />
            </Tabs.Tab>
          </Tabs.List>
        </Tabs.ListContainer>
        <Tabs.Panel className="p-0" id={"single"}>
          <ResourceList
            resource={resource}
            batch={machines}
            empty={t("Keine Fernmaschinen")}
            className="space-y-3"
          >
            {(machine) => (
              <MachineCard
                key={JSON.stringify(machine)}
                machine={machine}
                sandboxStatus={data?.sandboxStatuses?.find(
                  (status) => status.machineId === machine.id,
                )}
                onEdit={() => setEditing({ id: machine.id })}
                onRemove={() => void remove("machine", machine.id)}
                removing={resource.isBusy("machine", machine.id)}
              />
            )}
          </ResourceList>
        </Tabs.Panel>
        <Tabs.Panel className="p-0" id={"pools"}>
          <div className="space-y-3">
            <Button
              className="min-h-11"
              variant="secondary"
              onPress={() => setPoolEditor({})}
            >
              {t("YAML importieren / aktualisieren")}
            </Button>
            <ResourceList
              resource={resource}
              batch={pools}
              empty={t("Keine Pools")}
              className="space-y-3"
            >
              {(pool) => (
                <PoolCard
                  key={JSON.stringify(pool)}
                  pool={pool}
                  keys={data?.sshKeys ?? []}
                  busy={resource.isBusy("pool", pool.id)}
                  onEdit={() => setPoolEditor({ id: pool.id })}
                  onRemove={() => void remove("pool", pool.id)}
                />
              )}
            </ResourceList>
          </div>
        </Tabs.Panel>
      </Tabs>
      {editing && (!personal || user?.id) && (
        <RustDialog
          mode="machine"
          value={{ id: editing.id, owner: personal ? user?.id : undefined }}
          onClose={() => setEditing(null)}
        />
      )}
      {poolEditor && (
        <PoolEditor
          key={poolEditor.id}
          poolId={poolEditor.id}
          personal={personal}
          onClose={() => setPoolEditor(null)}
        />
      )}
    </>
  );
}

const poolTemplate = `id: rechenpool
name: Rechenpool
max_machines: 1
shared_home: false
workspace_root: /srv/zentrale/projects
single_user: true
sandbox: auto
machines:
  - id: worker-1
    name: Worker 1
    host: worker.example.org
    user: user
    properties: [GPU]
`;

function PoolEditor({
  poolId,
  personal,
  onClose,
}: {
  poolId?: string;
  personal: boolean;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const api = useAPI();
  const { data, error, loading } = useQuery<{ poolConfiguration: string }>(
    "query($poolId:String!){poolConfiguration(poolId:$poolId)}",
    { poolId },
    { enabled: Boolean(poolId) },
  );
  const title = t(poolId ? "Pool bearbeiten" : "Pool-Konfiguration");
  const [template] = useState(() =>
    personal
      ? poolTemplate.replace("id: rechenpool", `id: ${newResourceId()}`)
      : poolTemplate,
  );
  const yaml = poolId ? data?.poolConfiguration : template;

  if (yaml === undefined) {
    return (
      <Inspect title={title} onClose={onClose}>
        {loading ? <Loading /> : <Failure message={error} />}
      </Inspect>
    );
  }

  return (
    <Editor
      title={title}
      className="sm:max-w-4xl"
      fields={[
        {
          key: "yaml",
          label: "YAML",
          type: "yaml",
          required: true,
          description:
            t(
              "Den Anmeldeschlüssel verwaltet die Zentrale automatisch. Hostschlüssel und CAs können unter known_hosts hinterlegt werden.",
            ) +
            " " +
            t(
              "workspace_root muss auf allen Pool-Mitgliedern dieselbe persistente Freigabe bezeichnen. Bei gemeinsamem Home ist auch ein Pfad unter ~/ möglich.",
            ),
        },
      ]}
      initial={{ yaml }}
      onClose={onClose}
      onSave={(value) =>
        api.mutate(
          "mutation($yaml:String!,$poolId:String,$personal:Boolean!){savePool(yaml:$yaml,poolId:$poolId,personal:$personal){id}}",
          { yaml: value.yaml, poolId, personal },
        )
      }
    />
  );
}
