import { expect, test } from "@playwright/test";

test.describe("Bulk Ingest & Review Modal", () => {
  test("opens Talent Pool ingest action and displays review controls", async ({ page }) => {
    await page.goto("/");

    const nav = page.getByRole("navigation", { name: "Main navigation" });
    await nav.getByRole("button", { name: "Talent Pool", exact: true }).click();
    await expect(page.getByRole("heading", { name: "Global Talent Pool Bench" })).toBeVisible();

    const uploadBtn = page.getByRole("button", { name: "Ingest CVs", exact: true });
    await expect(uploadBtn).toBeVisible();
    await expect(uploadBtn).toBeEnabled();
  });

  test("preserves pending review modal on failed commit response", async ({ page }) => {
    let commitCalled = false;

    await page.route("**/api/resumes/preview", async (route) => {
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          items: [
            {
              id: "preview-1",
              staged_path: "/tmp/e2e-jane-doe.pdf",
              file_name: "jane-doe.pdf",
              first_name: "Jane",
              last_name: "Doe",
              email: "jane.doe@example.com",
              phone: null,
              linkedin_url: null,
              current_title: "Senior Engineer",
              current_company: "Acme Corp",
              tags: "rust, typescript",
              raw_text: "Jane Doe Senior Engineer",
              raw_text_len: 24,
              parse_method: "pdf",
              status: "ready",
              duplicate_candidate_id: null,
              error_message: null,
            },
          ],
          errors: [],
        }),
      });
    });

    await page.route("**/api/resumes/commit", async (route) => {
      commitCalled = true;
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
    const nav = page.getByRole("navigation", { name: "Main navigation" });
    await nav.getByRole("button", { name: "Talent Pool", exact: true }).click();
    await expect(page.getByRole("heading", { name: "Global Talent Pool Bench" })).toBeVisible();

    const fileInput = page.locator('input[type="file"]');
    await fileInput.setInputFiles({
      name: "jane-doe.pdf",
      mimeType: "application/pdf",
      buffer: Buffer.from("%PDF-1.4\n% e2e mock pdf\n"),
    });

    const reviewSidebarBtn = page.getByRole("button", { name: /1 resume ready/i });
    await expect(reviewSidebarBtn).toBeVisible();
    await reviewSidebarBtn.click();

    const reviewModal = page.getByRole("dialog", { name: "Review Parsed Resumes (1)" });
    await expect(reviewModal).toBeVisible();
    await expect(reviewModal.getByText("Review Parsed Resumes (1)")).toBeVisible();

    await reviewModal.getByRole("button", { name: "Ingest Selected (1)" }).click();

    await expect.poll(() => commitCalled).toBe(true);
    await expect(page.getByRole("alert")).toContainText("1 error(s)");
    await expect(reviewModal).toBeVisible();
    await expect(reviewSidebarBtn).toBeVisible();
  });
});
