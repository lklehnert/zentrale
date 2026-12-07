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
