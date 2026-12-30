export async function mountPoolEditor(
  host: HTMLElement,
  source: HTMLTextAreaElement,
  dark: boolean,
  label: string,
) {
  const { mountPoolEditor } = await import("./pool-monaco");
  if (host.isConnected) mountPoolEditor(host, source, dark, label);
}
