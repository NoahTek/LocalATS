import { expect, test } from "@playwright/test";

test("TalentCvTab: highlights keywords, edits CV text, and re-parses CV", async ({ page }) => {
  let rawText = "# Ada Lovelace\n\nSenior Rust and SQLite engineer with distributed systems experience.";
  let lastDetails: Record<string, unknown> | null = null;
  let putPayload: { raw_text?: string } | null = null;
  let reparsePayload: { ocr_engine?: string } | null = null;

  await page.route("**/api/candidates/*/resumes/e2e-resume-1/reparse", async (route) => {
    reparsePayload = route.request().postDataJSON() as { ocr_engine?: string };
    const details = lastDetails ? structuredClone(lastDetails) : { resumes: [] };
    (details as { resumes: Array<Record<string, unknown>> }).resumes = [
      {
        id: "e2e-resume-1",
        candidate_profile_id: (details as { profile?: { id?: string } }).profile?.id ?? "",
        file_name: "ada-lovelace.pdf",
        file_path: "/tmp/ada-lovelace.pdf",
        file_hash: "e2e-hash",
        file_size: 1024,
        parse_method: "ocria-nano",
        raw_text: rawText,
        created_at: new Date().toISOString(),
      },
    ];
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify(details),
    });
  });

  await page.route("**/api/candidates/*/resumes/e2e-resume-1", async (route) => {
    if (route.request().method() === "PUT") {
      putPayload = route.request().postDataJSON() as { raw_text?: string };
      rawText = putPayload.raw_text ?? rawText;
      const details = lastDetails ? structuredClone(lastDetails) : { resumes: [] };
      (details as { resumes: Array<Record<string, unknown>> }).resumes = [
        {
          id: "e2e-resume-1",
          candidate_profile_id: (details as { profile?: { id?: string } }).profile?.id ?? "",
          file_name: "ada-lovelace.pdf",
          file_path: "/tmp/ada-lovelace.pdf",
          file_hash: "e2e-hash",
          file_size: 1024,
          parse_method: "pdf",
          raw_text: rawText,
          created_at: new Date().toISOString(),
        },
      ];
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify(details),
      });
      return;
    }
    await route.continue();
  });

  await page.route(/\/api\/candidates\/[^/?#]+$/, async (route) => {
    if (route.request().method() !== "GET") {
      await route.continue();
      return;
    }
    const res = await route.fetch();
    const data = await res.json();
    if (data && data.profile) {
      data.resumes = [
        {
          id: "e2e-resume-1",
          candidate_profile_id: data.profile.id,
          file_name: "ada-lovelace.pdf",
          file_path: "/tmp/ada-lovelace.pdf",
          file_hash: "e2e-hash",
          file_size: 1024,
          parse_method: "pdf",
          raw_text: rawText,
          created_at: new Date().toISOString(),
        },
      ];
      lastDetails = data;
    }
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify(data),
    });
  });

  await page.goto("/");
  await page.getByRole("button", { name: "Talent Pool", exact: true }).click();
  await expect(page.getByText("Global Talent Pool Bench")).toBeVisible();

  await page.getByRole("button", { name: "Add Candidate" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByPlaceholder("First name *").fill("E2E_Cv");
  await dialog.getByPlaceholder("Last name").fill("Tester");
  await dialog.getByRole("button", { name: "Save Candidate" }).click();

  await expect(page.getByText("E2E_Cv Tester").first()).toBeVisible();

  // Switch to CV Text tab
  await page.getByRole("tab", { name: "CV Text" }).click();
  await expect(page.getByText("ada-lovelace.pdf")).toBeVisible();

  // Keyword highlighting
  const highlightInput = page.getByRole("textbox", { name: "Highlight keywords in CV" });
  await highlightInput.fill("Rust");
  await expect(page.locator("mark[data-cv-match-idx]").first()).toHaveText(/Rust/i);

  // Edit CV text
  await page.getByRole("button", { name: "Edit CV text" }).click();
  const editor = page.getByPlaceholder("Enter resume markdown or plain text...");
  await expect(editor).toBeVisible();
  await editor.fill("# Ada Lovelace\n\nUpdated CV text with Rust and TypeScript.");
  await page.getByRole("button", { name: "Save", exact: true }).click();

  await expect.poll(() => putPayload !== null).toBe(true);
  await expect(page.getByText("Updated CV text with")).toBeVisible();

  // Re-parse CV
  await page.getByRole("button", { name: "Re-parse CV" }).click();
  await expect.poll(() => reparsePayload !== null).toBe(true);
  await expect(page.getByText(/Re-parsed ada-lovelace\.pdf/)).toBeVisible();
});
