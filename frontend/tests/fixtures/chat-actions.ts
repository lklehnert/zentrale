import type { Page } from "@playwright/test";

export function chatActions(page: Page, project = true) {
  return page.getByRole("button", {
    name: project
      ? /^(Projektaktionen|Project actions)$/
      : /^(Unterhaltungsaktionen|Conversation actions)$/,
  });
}

export async function openChatContext(page: Page, project = true) {
  await chatActions(page, project).click();
  await page
    .getByRole("menuitem", { name: /^(Kontextfenster|Context window)$/ })
    .click();
}

export async function openWorkspace(page: Page) {
  await chatActions(page).click();
  await page
    .getByRole("menuitem", { name: /^(Arbeitsbereich|Workspace)$/ })
    .click();
  return page.getByRole("dialog", { name: /^(Arbeitsbereich|Workspace)$/ });
}

export async function openVMTerminal(page: Page) {
  const workspace = await openWorkspace(page);
  await workspace
    .getByRole("button", {
      name: /^(Terminal in der VM öffnen|Open terminal in VM)$/,
    })
    .click();
}
