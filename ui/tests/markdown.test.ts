import test from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";

const dom = new JSDOM("<!doctype html><html><body></body></html>");
(globalThis as unknown as Record<string, unknown>).window = dom.window;
(globalThis as unknown as Record<string, unknown>).document = dom.window.document;

test("renderMarkdownHtml renders markdown and sanitizes XSS payloads", async () => {
  const { renderMarkdownHtml } = await import("../src/lib/utils/markdown.ts");

  const sample = renderMarkdownHtml("Hello **world**");
  assert.match(sample, /<strong>world<\/strong>/);

  const safeLink = renderMarkdownHtml("[docs](https://example.com)");
  assert.match(safeLink, /href="https:\/\/example\.com"/);
  assert.match(safeLink, /target="_blank"/);
  assert.match(safeLink, /rel="noopener noreferrer"/);

  const xss = renderMarkdownHtml('[click](javascript:alert(1)) <script>alert(1)</script>');
  assert.doesNotMatch(xss, /<script/i);
  assert.doesNotMatch(xss, /javascript:/i);
});
