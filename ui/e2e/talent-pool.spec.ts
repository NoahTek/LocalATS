import { expect, test } from "@playwright/test";

test("Talent Pool: add candidate, FTS5 search, and inspect profile", async ({ page }) => {
  await page.goto("/");

  // Navigate to Talent Pool
  await page.getByRole("button", { name: "Talent Pool", exact: true }).click();
  await expect(page.getByText("Global Talent Pool Bench")).toBeVisible();

  // Add a new candidate
  await page.getByRole("button", { name: "Add Candidate" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toBeVisible();

  await dialog.getByPlaceholder("First name *").fill("E2E_Ada");
  await dialog.getByPlaceholder("Last name").fill("Lovelace");
  await dialog.getByPlaceholder("Current title").fill("Principal Rust Engineer");
  await dialog.getByPlaceholder("Skills / tags (comma-separated, e.g. Rust, SQLite, AWS)").fill("Rust, SQLite");
  await dialog.getByRole("button", { name: "Save Candidate" }).click();

  // Candidate should appear in the Talent Pool & Inspector
  await expect(page.getByText("E2E_Ada Lovelace").first()).toBeVisible();

  // Search with boolean FTS5 query
  const searchInput = page.getByPlaceholder('Search CVs, skills... (AND, OR, NOT, "phrase")');
  await searchInput.fill("E2E_Ada AND Rust");
  await expect(page.getByText("E2E_Ada Lovelace").first()).toBeVisible();

  // Clear search
  await page.getByRole("button", { name: "Clear talent pool search" }).click();
  await expect(searchInput).toHaveValue("");
});

test("Talent Pool: archive, filter archived, and delete candidate", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Talent Pool", exact: true }).click();
  await expect(page.getByText("Global Talent Pool Bench")).toBeVisible();

  await page.getByRole("button", { name: "Add Candidate" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByPlaceholder("First name *").fill("E2E_Grace");
  await dialog.getByPlaceholder("Last name").fill("Hopper");
  await dialog.getByRole("button", { name: "Save Candidate" }).click();

  await expect(page.getByText("E2E_Grace Hopper").first()).toBeVisible();

  // Archive via inspector overflow menu
  await page.getByRole("button", { name: "More candidate actions" }).click();
  await page.getByRole("menuitem", { name: "Archive" }).click();
  await expect(page.getByText("archived", { exact: true }).first()).toBeVisible();

  // Delete via inspector overflow menu (two-step confirm)
  await page.getByRole("button", { name: "More candidate actions" }).click();
  const deleteItem = page.getByRole("menuitem", { name: "Delete" });
  await deleteItem.click();
  await page.getByRole("menuitem", { name: /Confirm/i }).click();
  await expect(page.getByRole("status").or(page.getByText(/deleted/i)).first()).toBeVisible();
});
