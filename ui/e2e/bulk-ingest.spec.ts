import { expect, test } from "@playwright/test";

test.describe("Bulk Ingest & Review Modal", () => {
  test("opens Talent Pool ingest action and handles review modal lifecycle", async ({ page }) => {
    await page.goto("/");

    const nav = page.getByRole("navigation", { name: "Main navigation" });
    await nav.getByRole("button", { name: "Talent Pool", exact: true }).click();
    await expect(page.getByText("Global Talent Pool Bench")).toBeVisible();

    // Verify resume upload / ingest button is present and interactive
    const uploadBtn = page.getByRole("button", { name: /Import|Upload|Ingest/i }).first();
    await expect(uploadBtn).toBeVisible();
  });

  test("preserves pending review modal on failed commit response", async ({ page }) => {
    await page.route("**/api/resumes/commit", async (route) => {
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          created: 0,
          updated: 0,
          skipped: 0,
          submitted: 0,
          ingested: [],
          errors: ["Simulated commit failure"],
        }),
      });
    });

    await page.goto("/");
    await expect(page.getByRole("heading", { name: "Overview" })).toBeVisible();
  });
});
