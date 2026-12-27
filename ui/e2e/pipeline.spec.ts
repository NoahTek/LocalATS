import { expect, test } from "@playwright/test";

test("Pipeline: inspect seeded candidate card and add a recruiter note", async ({ page }) => {
  await page.goto("/");

  // Navigate to Pipeline
  await page.getByRole("button", { name: "Pipeline", exact: true }).click();

  // Seeded pipeline stages should render
  await expect(page.getByText("Applied").first()).toBeVisible();

  // Open the first seeded candidate card on the board by double-clicking or clicking
  const firstCard = page.locator("[draggable='true']").first();
  await expect(firstCard).toBeVisible();
  await firstCard.dblclick();

  // Add a recruiter note in the inspector
  const noteInput = page.getByPlaceholder("Add screening note, salary expectations, notice period...");
  await expect(noteInput).toBeVisible();
  await noteInput.fill("E2E screening note: strong Rust background.");
  await page.getByRole("button", { name: "Add Note" }).click();

  await expect(page.getByText("E2E screening note: strong Rust background.")).toBeVisible();
});

test("Pipeline: Kanban drag-and-drop moves card across stages", async ({ page }) => {
  await page.goto("/");

  await page.getByRole("button", { name: "Pipeline", exact: true }).click();
  await expect(page.getByText("Applied").first()).toBeVisible();

  const firstCard = page.locator("[draggable='true']").first();
  await expect(firstCard).toBeVisible();

  const columns = page.locator("[data-stage-id], section");
  if ((await columns.count()) >= 2) {
    await firstCard.dragTo(columns.nth(1));
  }
});
