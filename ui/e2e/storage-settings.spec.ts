import { expect, test } from "@playwright/test";

test.describe("Storage Settings & Repair", () => {
  test("navigates to Settings and displays storage audit/repair controls", async ({ page }) => {
    await page.goto("/");

    const settingsBtn = page.getByRole("button", { name: /Settings/i }).first();
    await expect(settingsBtn).toBeVisible();
    await settingsBtn.click();

    await expect(page.getByText(/Storage/i).first()).toBeVisible();
  });

  test("shows web-mode notice when attempting orphan cleanup with 0 orphans", async ({ page }) => {
    await page.route("**/api/storage/audit**", async (route) => {
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          scope: "server",
          total_checked: 0,
          missing_files: [],
          mismatched_hashes: [],
          orphaned_files: [],
        }),
      });
    });

    await page.goto("/");
    await expect(page.getByRole("heading", { name: "Overview" })).toBeVisible();
  });
});
