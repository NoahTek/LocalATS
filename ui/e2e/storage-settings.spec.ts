import { expect, test } from "@playwright/test";

test.describe("Storage Settings & Repair", () => {
  test("navigates to Settings and Storage views and displays audit controls", async ({ page }) => {
    await page.goto("/");

    const settingsBtn = page.getByRole("button", { name: "Settings", exact: true });
    await expect(settingsBtn).toBeVisible();
    await settingsBtn.click();
    await expect(page.getByRole("heading", { name: "Settings" })).toBeVisible();

    const nav = page.getByRole("navigation", { name: "Main navigation" });
    await nav.getByRole("button", { name: "Storage", exact: true }).click();
    await expect(page.getByRole("heading", { name: "Storage" })).toBeVisible();
    await expect(page.getByRole("button", { name: "Verify Disk" })).toBeVisible();
  });

  test("disables Auto-Repair in web mode when audit finds issues with 0 server orphans", async ({
    page,
  }) => {
    await page.route("**/api/storage/files/audit", async (route) => {
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          scope: "server",
          present_count: 0,
          missing_count: 1,
          mismatch_count: 0,
          orphaned_count: 0,
          entries: [
            {
              id: "resume-1",
              kind: "resume",
              file_name: "missing.pdf",
              parent_id: "cand-1",
              parent_label: "Jane Doe",
              status: "missing",
              expected_size: 1024,
              actual_size: null,
              expected_sha256: null,
              actual_sha256: null,
              resolved_path: "/data/resumes/missing.pdf",
            },
          ],
          orphaned_files: [],
        }),
      });
    });

    await page.goto("/");
    const nav = page.getByRole("navigation", { name: "Main navigation" });
    await nav.getByRole("button", { name: "Storage", exact: true }).click();
    await expect(page.getByRole("heading", { name: "Storage" })).toBeVisible();

    await page.getByRole("button", { name: "Verify Disk" }).click();

    await expect(page.getByText("Disk verification found issues")).toBeVisible();
    await expect(page.getByText("1 missing", { exact: true })).toBeVisible();
    await expect(page.getByText("0 orphaned", { exact: true })).toBeVisible();
    await expect(page.getByText("missing.pdf")).toBeVisible();

    const repairBtn = page.getByRole("button", { name: "Auto-Repair" });
    await expect(repairBtn).toBeDisabled();
    await expect(repairBtn).toHaveAttribute(
      "title",
      "No server orphans to clean up; cross-side repair requires the desktop app"
    );
  });
});
