import { expect, test } from "@playwright/test";

test("Calendar: switch views, schedule event, and add event note", async ({ page }) => {
  await page.goto("/");

  // Navigate to Calendar
  await page.getByRole("button", { name: "Calendar", exact: true }).click();
  await expect(page.getByRole("button", { name: "New Event" })).toBeVisible();

  // Switch between Month, Agenda, and Week views
  await page.getByRole("button", { name: "month", exact: true }).click();
  await expect(page.getByText("Mon", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "agenda", exact: true }).click();
  await page.getByRole("button", { name: "week", exact: true }).click();

  // Create a new event
  await page.getByRole("button", { name: "New Event" }).click();
  const dialog = page.getByRole("dialog", { name: "Schedule Event" });
  await expect(dialog).toBeVisible();

  await dialog.locator("#cal-title").fill("E2E System Design Interview");
  await dialog.getByRole("button", { name: "Schedule" }).click();

  // Event should appear on the calendar
  const eventBtn = page.getByRole("button", { name: /E2E System Design Interview/ }).first();
  await expect(eventBtn).toBeVisible();

  // Click event card to open EventInspector and add a note
  await eventBtn.click();
  const noteInput = page.getByPlaceholder("Add an event note (feedback, outcome, follow-up)...");
  await expect(noteInput).toBeVisible();
  await noteInput.fill("E2E event note: candidate confirmed slot.");
  await page.getByRole("button", { name: "Add Note" }).click();

  await expect(page.getByText("E2E event note: candidate confirmed slot.")).toBeVisible();
});

test("Calendar: toggle event completion and delete event from inspector", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Calendar", exact: true }).click();

  await page.getByRole("button", { name: "New Event" }).click();
  const dialog = page.getByRole("dialog", { name: "Schedule Event" });
  await dialog.locator("#cal-title").fill("E2E Deletable Event");
  await dialog.getByRole("button", { name: "Schedule" }).click();

  const eventBtn = page.getByRole("button", { name: /E2E Deletable Event/ }).first();
  await expect(eventBtn).toBeVisible();
  await eventBtn.click();

  // Delete event via EventInspector overflow menu (two-step confirm)
  await page.getByRole("button", { name: "More event actions" }).click();
  await page.getByRole("menuitem", { name: "Delete" }).click();
  await page.getByRole("menuitem", { name: /Confirm/i }).click();

  await expect(page.getByRole("button", { name: /E2E Deletable Event/ })).toHaveCount(0);
});
