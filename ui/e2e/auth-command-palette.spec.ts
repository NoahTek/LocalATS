import { expect, test } from "@playwright/test";

test.describe("AuthTokenModal & CommandPalette Escape handling", () => {
  test("opens and closes CommandPalette with Escape", async ({ page }) => {
    await page.goto("/");
    await expect(page.getByRole("heading", { name: "Overview" })).toBeVisible();

    await page.keyboard.press("Control+k");
    const palette = page.getByRole("dialog", { name: "Quick jump search" });
    await expect(palette).toBeVisible();
    await expect(palette.getByRole("combobox", { name: "Quick jump search" })).toBeFocused();

    await page.keyboard.press("Escape");
    await expect(palette).toBeHidden();
  });

  test("prompts AuthTokenModal on 401 and retries request with entered Bearer token", async ({
    page,
  }) => {
    const testToken = "e2e-secret-token";
    let sawUnauthorized = false;
    let seenAuthHeader: string | null = null;

    await page.route("**/api/clients**", async (route) => {
      const auth = route.request().headers()["authorization"] ?? null;
      if (!auth) {
        sawUnauthorized = true;
        await route.fulfill({
          status: 401,
          contentType: "application/json",
          body: JSON.stringify({ error: "Unauthorized" }),
        });
        return;
      }
      seenAuthHeader = auth;
      await route.continue();
    });

    await page.goto("/");

    const authDialog = page.getByRole("dialog", { name: "Access Token Required" });
    await expect(authDialog).toBeVisible();
    expect(sawUnauthorized).toBe(true);

    await authDialog.getByPlaceholder("Enter access token").fill(testToken);
    await authDialog.getByRole("button", { name: "Continue" }).click();

    await expect(authDialog).toBeHidden();
    await expect(page.getByRole("heading", { name: "Overview" })).toBeVisible();
    expect(seenAuthHeader).toBe(`Bearer ${testToken}`);
  });
});
