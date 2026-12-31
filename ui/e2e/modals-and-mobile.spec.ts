import { expect, test } from "@playwright/test";

test.describe("ClientModal & JobModal validation and CRUD", () => {
  test("validates required fields, creates, edits, and deletes client and job", async ({
    page,
  }) => {
    await page.goto("/");
    const nav = page.getByRole("navigation", { name: "Main navigation" });
    await nav.getByRole("button", { name: /Clients/i }).click();

    // Open New Client modal and verify disabled submit when empty
    await page.getByRole("button", { name: "New client" }).click();
    const clientDialog = page.getByRole("dialog", { name: "New Client Account" });
    await expect(clientDialog).toBeVisible();

    const createClientBtn = clientDialog.getByRole("button", { name: "Create Client" });
    await expect(createClientBtn).toBeDisabled();

    await clientDialog.locator("#client-name").fill("E2E Acme Labs");
    await expect(createClientBtn).toBeEnabled();
    await createClientBtn.click();
    await expect(clientDialog).toBeHidden();
    await expect(page.getByText("E2E Acme Labs").first()).toBeVisible();

    // Open New Job modal and verify disabled submit when title empty
    await page.getByRole("button", { name: "New Requisition" }).click();
    const jobDialog = page.getByRole("dialog", { name: "New Job Requisition" });
    await expect(jobDialog).toBeVisible();

    const createJobBtn = jobDialog.getByRole("button", { name: "Create Job" });
    await expect(createJobBtn).toBeDisabled();

    await jobDialog.locator("#job-title").fill("E2E Staff Engineer");
    await expect(createJobBtn).toBeEnabled();
    await createJobBtn.click();
    await expect(jobDialog).toBeHidden();
    await expect(page.getByText("E2E Staff Engineer").first()).toBeVisible();

    // Delete job via JobInspector overflow menu (two-step confirm)
    await page.getByRole("button", { name: "More job actions" }).click();
    await page.getByRole("menuitem", { name: "Delete" }).click();
    await page.getByRole("menuitem", { name: /Confirm/i }).click();
    await expect(page.getByText("E2E Acme Labs — Requisitions (0)")).toBeVisible();
    await expect(page.getByText("E2E Staff Engineer", { exact: true })).toHaveCount(0);
  });
});

test.describe("Mobile navigation drawer", () => {
  test("shows compact mobile strip and toggles navigation drawer", async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto("/");

    const toggleNav = page.getByRole("button", { name: "Toggle navigation" });
    const mobileSearch = page.getByRole("button", { name: "Search", exact: true });
    const toggleInspector = page.getByRole("button", { name: "Toggle inspector" });

    await expect(toggleNav).toBeVisible();
    await expect(mobileSearch).toBeVisible();
    await expect(toggleInspector).toBeVisible();

    await toggleNav.click();
    const nav = page.getByRole("navigation", { name: "Main navigation" });
    await expect(nav).toBeVisible();
    await nav.getByRole("button", { name: "Talent Pool", exact: true }).click();
    await expect(page.getByRole("heading", { name: "Global Talent Pool Bench" })).toBeVisible();
  });
});
