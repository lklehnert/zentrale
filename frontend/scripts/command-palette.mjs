import { expect } from "@playwright/test";

export async function chooseCommand(page, text) {
  const root = page.locator("html");
  await expect(root).not.toHaveAttribute("data-kit-dialog", "");
  await page.keyboard.press("Control+k");
  await expect(root).toHaveAttribute("data-kit-palette", "");
  // GPUI Kit's web platform uses an IME receiver for the focused input.
  await expect
    .poll(() =>
      page.evaluate(() => {
        const input = document.activeElement;
        return input?.tagName === "TEXTAREA" && input.id === "";
      }),
    )
    .toBe(true);
  await page.keyboard.insertText(text);
  await page.keyboard.press("Enter");
  await expect(root).not.toHaveAttribute("data-kit-palette", "");
}
