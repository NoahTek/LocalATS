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

  test("navigates CommandPalette results with keyboard arrows and Enter", async ({ page }) => {
    await page.goto("/");
    await expect(page.getByRole("heading", { name: "Overview" })).toBeVisible();

    await page.keyboard.press("Control+k");
    const palette = page.getByRole("dialog", { name: "Quick jump search" });
    const combobox = palette.getByRole("combobox", { name: "Quick jump search" });
    await expect(palette).toBeVisible();

    const options = palette.getByRole("option");
    const count = await options.count();
    expect(count).toBeGreaterThan(1);

    await expect(options.nth(0)).toHaveAttribute("aria-selected", "true");
    await combobox.press("ArrowDown");
    await expect(options.nth(1)).toHaveAttribute("aria-selected", "true");
    await combobox.press("ArrowUp");
    await expect(options.nth(0)).toHaveAttribute("aria-selected", "true");

    await combobox.fill("Settings");
    const settingsOption = palette.getByRole("option", { name: /Settings/i }).first();
    await expect(settingsOption).toBeVisible();
    await combobox.press("Enter");

    await expect(palette).toBeHidden();
    await expect(page.getByRole("heading", { name: /Settings/i }).first()).toBeVisible();
  });

  test("does not open CommandPalette over another open modal", async ({ page }) => {
    await page.goto("/");
    const nav = page.getByRole("navigation", { name: "Main navigation" });
    await nav.getByRole("button", { name: "Talent Pool", exact: true }).click();
    await page.getByRole("button", { name: "Add Candidate" }).click();

    const candidateDialog = page.getByRole("dialog").first();
    await expect(candidateDialog).toBeVisible();

    await page.keyboard.press("Control+k");
    await expect(page.getByRole("dialog", { name: "Quick jump search" })).toBeHidden();
    await expect(candidateDialog).toBeVisible();

    await page.keyboard.press("Escape");
    await expect(candidateDialog).toBeHidden();
  });
});
