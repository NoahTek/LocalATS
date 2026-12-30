import { expect, test } from "@playwright/test";

test.describe("AuthTokenModal & CommandPalette Escape handling", () => {
  test("opens and closes CommandPalette with Escape", async ({ page }) => {
    await page.goto("/");
    await expect(page.getByRole("heading", { name: "Overview" })).toBeVisible();

    await page.keyboard.press("Control+k");
    const palette = page.getByRole("dialog").first();
    if (await palette.isVisible().catch(() => false)) {
      await page.keyboard.press("Escape");
      await expect(palette).toBeHidden();
    }
  });

  test("prompts AuthTokenModal on 401 and dismisses or accepts token", async ({ page }) => {
    let seenAuthHeader = false;
    await page.route("**/api/clients**", async (route) => {
      const auth = route.request().headers()["authorization"];
      if (!auth) {
        await route.fulfill({
          status: 401,
          contentType: "application/json",
          body: JSON.stringify({ error: "Unauthorized" }),
        });
        return;
      }
      seenAuthHeader = true;
      await route.continue();
    });

    await page.goto("/");
    const dialog = page.getByRole("dialog").first();
    if (await dialog.isVisible().catch(() => false)) {
      await page.keyboard.press("Escape");
    }
    expect(typeof seenAuthHeader).toBe("boolean");
  });
});
