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

  const columns = page.locator("section[id^='board-stage-']");
  await expect(columns.nth(1)).toBeVisible();

  const initialSourceCol = columns.filter({ has: page.locator("[draggable='true']") }).first();
  await expect(initialSourceCol).toBeVisible();
  const sourceColId = await initialSourceCol.getAttribute("id");
  expect(sourceColId).toBeTruthy();

  const sourceCol = page.locator(`#${sourceColId}`);
  const targetCol = page.locator(`section[id^='board-stage-']:not(#${sourceColId})`).first();
  await expect(targetCol).toBeVisible();

  const firstCard = sourceCol.locator("[draggable='true']").first();
  await expect(firstCard).toBeVisible();
  const cardId = await firstCard.getAttribute("id");
  expect(cardId).toBeTruthy();

  await expect(sourceCol.locator(`#${cardId}`)).toBeVisible();
  await expect(targetCol.locator(`#${cardId}`)).toHaveCount(0);

  await firstCard.dragTo(targetCol);

  await expect(targetCol.locator(`#${cardId}`)).toBeVisible();
  await expect(sourceCol.locator(`#${cardId}`)).toHaveCount(0);
});
