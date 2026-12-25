import { useAPI } from "./api";
import { PreferenceControls, useI18n } from "./preferences";
import { RustDialog } from "./rust-dialog";

export function Authentication({ setup }: { setup: boolean }) {
  const api = useAPI();
  const { locale } = useI18n();
  return (
    <main className="min-h-dvh bg-background">
      <div className="flex flex-wrap justify-end gap-4 px-4 py-3 sm:px-6">
        <PreferenceControls />
      </div>
      <RustDialog
        key={locale + String(setup)}
        mode="authenticate"
        value={{ setup }}
        onClose={() => {
          void api.bootstrapSession().catch(() => location.reload());
        }}
      />
    </main>
  );
}
