import test from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import type { SanitizedHtml } from "../src/lib/utils/markdown.ts";
import {
  ACTIVE_MATCH_CLASS,
  INACTIVE_MATCH_CLASS,
  buildCvHighlightRegex,
  highlightSanitizedCvHtml,
} from "../src/lib/utils/cvHighlight.ts";

const asSanitized = (html: string): SanitizedHtml => html as SanitizedHtml;

function installDom(t: test.TestContext): void {
  const dom = new JSDOM("<!doctype html><html><body></body></html>");
  const prevDocument = globalThis.document;
  const prevNodeFilter = globalThis.NodeFilter;
  (globalThis as unknown as { document: Document }).document = dom.window.document;
  (globalThis as unknown as { NodeFilter: typeof NodeFilter }).NodeFilter =
    dom.window.NodeFilter;
  t.after(() => {
    (globalThis as unknown as { document: Document | undefined }).document = prevDocument;
    (globalThis as unknown as { NodeFilter: typeof NodeFilter | undefined }).NodeFilter =
      prevNodeFilter;
    dom.window.close();
  });
}

test("buildCvHighlightRegex returns null for empty, whitespace, or unclosed empty quote", () => {
  assert.equal(buildCvHighlightRegex(""), null);
  assert.equal(buildCvHighlightRegex("   \t\n  "), null);
  assert.equal(buildCvHighlightRegex('""'), null);
  assert.equal(buildCvHighlightRegex('"'), null);
});

test("buildCvHighlightRegex handles unquoted tokens, quoted phrases, and regex metacharacters", () => {
  const re = buildCvHighlightRegex('C++ "distributed  systems" (rust)');
  assert.ok(re instanceof RegExp);
  assert.equal(re.flags, "gi");

  const sample = "Built c++ and distributed   systems in (Rust)!";
  const matches = sample.match(re);
  assert.deepEqual(matches, ["c++", "distributed   systems", "(Rust)"]);
});

test("highlightSanitizedCvHtml handles empty html and empty query", (t) => {
  installDom(t);
  assert.deepEqual(highlightSanitizedCvHtml(asSanitized(""), "rust"), { html: "", total: 0 });
  assert.deepEqual(highlightSanitizedCvHtml(asSanitized("<p>Rust engineer</p>"), "   "), {
    html: "<p>Rust engineer</p>",
    total: 0,
  });
});

test("highlightSanitizedCvHtml wraps matches sequentially and skips script/style tags", (t) => {
  installDom(t);
  const input =
    "<style>.rust { color: red; }</style>" +
    "<script>const lang = 'rust';</script>" +
    "<p>Rust developer with experience in <strong>Rust</strong> and rust async.</p>";

  const result = highlightSanitizedCvHtml(asSanitized(input), "rust");
  assert.equal(result.total, 3);
  assert.ok(result.html.includes(`<mark data-cv-match-idx="0" class="${INACTIVE_MATCH_CLASS}">Rust</mark>`));
  assert.ok(result.html.includes(`<mark data-cv-match-idx="1" class="${INACTIVE_MATCH_CLASS}">Rust</mark>`));
  assert.ok(result.html.includes(`<mark data-cv-match-idx="2" class="${INACTIVE_MATCH_CLASS}">rust</mark>`));
  assert.ok(result.html.includes("<style>.rust { color: red; }</style>"));
  assert.ok(result.html.includes("<script>const lang = 'rust';</script>"));
  assert.notEqual(ACTIVE_MATCH_CLASS, INACTIVE_MATCH_CLASS);
});
