import { Button, Tabs } from "@heroui/react";
import { useState } from "react";

import { PERSONAL_RESOURCES } from "./api";
import { MachineCard } from "./machine-card";
import { RustDialog } from "./rust-dialog";
import { PoolCard } from "./pool-card";
import { ResourceList, useResourcePage } from "./resource-page";
import { useBatch } from "./batches";
import { useI18n } from "./preferences";
import { Failure, Title } from "./ui";
import { Icon } from "./icons";
import { useSessionUser } from "./session";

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
        <RustDialog
          mode="pool"
          value={{ id: poolEditor.id, personal }}
          onClose={() => setPoolEditor(null)}
        />
      )}
    </>
  );
}
