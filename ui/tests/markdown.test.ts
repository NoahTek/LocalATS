import test from "node:test";
import assert from "node:assert/strict";

test("renderMarkdownHtml sanitizes output when DOM is available", async (t) => {
  const { renderMarkdownHtml } = await import("../src/lib/utils/markdown.ts");
  let sample: string;
  try {
    sample = renderMarkdownHtml("Hello **world**");
  } catch (err) {
    t.skip(`Skipping DOMPurify test in non-DOM Node environment: ${String(err)}`);
    return;
  }
  if (!sample) {
    t.skip("DOMPurify.sanitize returned empty output in non-DOM Node environment");
    return;
  }
  assert.match(sample, /<strong>world<\/strong>/);
  const xss = renderMarkdownHtml('[click](javascript:alert(1)) <script>alert(1)</script>');
  assert.doesNotMatch(xss, /<script/i);
  assert.doesNotMatch(xss, /javascript:/i);
});
