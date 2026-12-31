import test from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";

const dom = new JSDOM("<!doctype html><html><body></body></html>");
(globalThis as unknown as Record<string, unknown>).window = dom.window;
(globalThis as unknown as Record<string, unknown>).document = dom.window.document;

test("renderMarkdownHtml renders safe markdown elements and links", async () => {
  const { renderMarkdownHtml } = await import("../src/lib/utils/markdown.ts");

  const sample = renderMarkdownHtml(
    [
      "# Summary",
      "",
      "Hello **world** and *everyone*.",
      "",
      "- Rust",
      "- TypeScript",
      "",
      "1. First",
      "2. Second",
      "",
      "| Skill | Level |",
      "| --- | --- |",
      "| Go | Senior |",
      "",
      "```ts",
      "const x = 1;",
      "```",
    ].join("\n")
  );
  assert.match(sample, /<h1>Summary<\/h1>/);
  assert.match(sample, /<strong>world<\/strong>/);
  assert.match(sample, /<em>everyone<\/em>/);
  assert.match(sample, /<ul>/);
  assert.match(sample, /<ol>/);
  assert.match(sample, /<li>Rust<\/li>/);
  assert.match(sample, /<table>/);
  assert.match(sample, /<thead>/);
  assert.match(sample, /<tbody>/);
  assert.match(sample, /<th>Skill<\/th>/);
  assert.match(sample, /<td>Go<\/td>/);
  assert.match(sample, /<pre><code>/);

  const httpLink = renderMarkdownHtml("[http](http://example.com)");
  assert.match(httpLink, /href="http:\/\/example\.com"/);
  assert.match(httpLink, /target="_blank"/);
  assert.match(httpLink, /rel="noopener noreferrer"/);

  const httpsLink = renderMarkdownHtml("[docs](https://example.com)");
  assert.match(httpsLink, /href="https:\/\/example\.com"/);
  assert.match(httpsLink, /target="_blank"/);
  assert.match(httpsLink, /rel="noopener noreferrer"/);

  const mailtoLink = renderMarkdownHtml("[email](mailto:test@example.com)");
  assert.match(mailtoLink, /href="mailto:test@example\.com"/);
  assert.match(mailtoLink, /target="_blank"/);
  assert.match(mailtoLink, /rel="noopener noreferrer"/);
});

test("renderMarkdownHtml strips unsafe HTML tags and disallowed link protocols", async () => {
  const { renderMarkdownHtml } = await import("../src/lib/utils/markdown.ts");

  const payload = [
    '![pixel](https://evil.example/track.png)',
    '<img src="https://evil.example/raw.png" alt="raw" />',
    '<form action="https://evil.example/steal"><input name="pw" type="password" /><button>Send</button></form>',
    '<svg onload="alert(1)"><circle cx="5" cy="5" r="5" /></svg>',
    '<script>alert(1)</script>',
    '<iframe src="https://evil.example/embed"></iframe>',
    '[bad-js](javascript:alert(1))',
    '[bad-data](data:text/html,<script>alert(1)</script>)',
  ].join("\n\n");

  const sanitized = renderMarkdownHtml(payload);

  assert.doesNotMatch(sanitized, /<img/i);
  assert.doesNotMatch(sanitized, /<form/i);
  assert.doesNotMatch(sanitized, /<input/i);
  assert.doesNotMatch(sanitized, /<button/i);
  assert.doesNotMatch(sanitized, /<svg/i);
  assert.doesNotMatch(sanitized, /<script/i);
  assert.doesNotMatch(sanitized, /<iframe/i);
  assert.doesNotMatch(sanitized, /javascript:/i);
  assert.doesNotMatch(sanitized, /data:/i);
  assert.doesNotMatch(sanitized, /href=/i);
  assert.doesNotMatch(sanitized, /target=/i);
  assert.doesNotMatch(sanitized, /rel=/i);
  assert.match(sanitized, /bad-js/);
  assert.match(sanitized, /bad-data/);

  const relativeLink = renderMarkdownHtml("[relative](/local/path)");
  assert.doesNotMatch(relativeLink, /href=/i);
  assert.doesNotMatch(relativeLink, /target=/i);
  assert.doesNotMatch(relativeLink, /rel=/i);
});

test("renderMarkdownHtml does not leak DOMPurify hooks globally", async () => {
  const { default: DOMPurify } = await import("dompurify");
  const { renderMarkdownHtml } = await import("../src/lib/utils/markdown.ts");

  renderMarkdownHtml("[docs](https://example.com)");
  const other = DOMPurify.sanitize('<a href="https://example.org">ok</a>');
  assert.doesNotMatch(other, /target=/i);
  assert.doesNotMatch(other, /rel=/i);
});
