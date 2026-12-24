import { Button } from "@heroui/react";
import { useState } from "react";
import { useQuery } from "./api";
import type { User } from "./generated";
import { useI18n } from "./preferences";
import { RustDialog } from "./rust-dialog";
import { Failure } from "./ui";

const userFields =
  "id username name role disabled canCreateProjects monthlyTokenLimit monthlyCostLimit";
const emptyUser: User = {
  id: "",
  username: "",
  name: "",
  role: "user",
  disabled: false,
  canCreateProjects: false,
  monthlyTokenLimit: 0,
  monthlyCostLimit: 0,
};

export function AccountSettings() {
  const { t } = useI18n();
  const { data, error } = useQuery<{ users: User[] }>(
    `query{users{${userFields}}}`,
  );
  const [editing, setEditing] = useState<User | null>(null);
  const [assigning, setAssigning] = useState<User | null>(null);

  return (
    <section className="space-y-3 border-t border-border pt-6">
      <header className="flex items-center justify-between gap-3">
        <h2 className="font-medium">{t("Benutzer")}</h2>
        <Button variant="secondary" onPress={() => setEditing(emptyUser)}>
          {t("Benutzer hinzufügen")}
        </Button>
      </header>
      <Failure message={error} />
      <ul className="divide-y divide-border">
        {data?.users.map((user) => (
          <li key={user.id} className="flex items-center gap-1">
            <Button
              variant="ghost"
              className="min-h-11 w-full justify-between px-3"
              onPress={() => setEditing(user)}
            >
              <span className="truncate">
                {user.name} <span className="text-muted">@{user.username}</span>
              </span>
              <span className="text-muted">
                {t(
                  user.disabled
                    ? "Deaktiviert"
                    : user.role === "admin"
                      ? "Admin"
                      : "Benutzer",
                )}
              </span>
            </Button>
            {user.role !== "admin" && (
              <Button
                size="sm"
                variant="secondary"
                onPress={() => setAssigning(user)}
              >
                {t("Maschinenfreigaben")}
              </Button>
            )}
          </li>
        ))}
      </ul>
      {editing && (
        <RustDialog
          mode="user"
          value={editing}
          onClose={() => setEditing(null)}
        />
      )}
      {assigning && (
        <RustDialog
          mode="grants"
          value={assigning}
          onClose={() => setAssigning(null)}
        />
      )}
    </section>
  );
}
