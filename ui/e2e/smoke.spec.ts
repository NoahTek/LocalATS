import { expect, test } from "@playwright/test";

test.describe("LocalATS Smoke Suite", () => {
  test("1. App boot & Overview dashboard renders seeded data", async ({ page }) => {
    await page.goto("/");

    await expect(page.getByRole("heading", { name: "Overview" })).toBeVisible();
    await expect(page.getByText(/candidates in pool/)).toBeVisible();

    const metrics = page.getByRole("region", { name: "Workspace metrics" });
    await expect(metrics).toBeVisible();
    await expect(metrics.getByText("Open Roles", { exact: true })).toBeVisible();
    await expect(metrics.getByText("Active Pipeline", { exact: true })).toBeVisible();
    await expect(metrics.getByText("Talent Pool", { exact: true })).toBeVisible();
    await expect(metrics.getByText("Clients", { exact: true })).toBeVisible();

    await expect(page.getByRole("region", { name: "Open roles" })).toBeVisible();
    await expect(page.getByRole("region", { name: "Recent talent pool additions" })).toBeVisible();
    await expect(page.getByRole("button", { name: "Expand inspector" })).toBeVisible();
  });

  test("2. Navigation across Overview, Clients & Jobs, Talent Pool, and Calendar", async ({ page }) => {
    await page.goto("/");
    const nav = page.getByRole("navigation", { name: "Main navigation" });

    await nav.getByRole("button", { name: "Clients & Jobs", exact: true }).click();
    await expect(page.getByRole("heading", { name: /Clients \(\d+\)/ })).toBeVisible();

    await nav.getByRole("button", { name: "Talent Pool", exact: true }).click();
    await expect(page.getByText("Global Talent Pool Bench")).toBeVisible();

    await nav.getByRole("button", { name: "Calendar", exact: true }).click();
    await expect(page.getByRole("button", { name: "New Event" })).toBeVisible();

    await nav.getByRole("button", { name: "Overview", exact: true }).click();
    await expect(page.getByRole("heading", { name: "Overview" })).toBeVisible();
  });

  test("3. Open a client inspector tab and close it", async ({ page }) => {
    await page.goto("/");
    const nav = page.getByRole("navigation", { name: "Main navigation" });

    await nav.getByRole("button", { name: "Clients & Jobs", exact: true }).click();
    const allClientsBtn = page.getByRole("button", { name: "All Clients" });
    await expect(allClientsBtn).toBeVisible();

    // The first client card immediately follows the "All Clients" button
    const firstClientCard = allClientsBtn.locator("xpath=following-sibling::button[1]");
    await expect(firstClientCard).toBeVisible();

    await firstClientCard.dblclick();

    const clientCategoryTab = page.getByRole("tab", { name: "Client", exact: true });
    await expect(clientCategoryTab).toBeVisible();
    await clientCategoryTab.hover();

    const closeTabBtn = page.getByRole("button", { name: "Close all Client tabs", exact: true });
    await expect(closeTabBtn).toBeVisible();

    await closeTabBtn.click();
    await expect(closeTabBtn).toBeHidden();
    await expect(page.getByRole("button", { name: "Expand inspector" })).toBeVisible();
  });

  test("4. Create client via modal and search Talent Pool", async ({ page }) => {
    await page.goto("/");
    const nav = page.getByRole("navigation", { name: "Main navigation" });

    // Create a new client via modal
    await nav.getByRole("button", { name: "Clients & Jobs", exact: true }).click();
    await page.getByRole("button", { name: "New client" }).click();

    const clientDialog = page.getByRole("dialog", { name: "New Client" });
    await expect(clientDialog).toBeVisible();
    await clientDialog.getByPlaceholder("Client company name *").fill("E2E_Acme Corp");
    await clientDialog.getByPlaceholder("Contact name").fill("Jane Doe");
    await clientDialog.getByRole("button", { name: "Create Client" }).click();

    await expect(page.getByText("E2E_Acme Corp").first()).toBeVisible();

    // Search Talent Pool and clear search
    await nav.getByRole("button", { name: "Talent Pool", exact: true }).click();
    await expect(page.getByText("Global Talent Pool Bench")).toBeVisible();

    const searchInput = page.getByPlaceholder('Search CVs, skills... (AND, OR, NOT, "phrase")');
    await searchInput.fill("Rust");
    await expect(searchInput).toHaveValue("Rust");

    await page.getByRole("button", { name: "Clear talent pool search" }).click();
    await expect(searchInput).toHaveValue("");
  });
});
