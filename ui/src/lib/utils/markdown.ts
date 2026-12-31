import DOMPurify from "dompurify";
import { marked } from "marked";

/** Branded string representing HTML that has been sanitized by DOMPurify. */
export type SanitizedHtml = string & { readonly __sanitizedHtml: unique symbol };

const ALLOWED_LINK_PROTOCOLS = new Set(["http:", "https:", "mailto:"]);

const ALLOWED_TAGS = [
  "p",
  "br",
  "h1",
  "h2",
  "h3",
  "h4",
  "h5",
  "h6",
  "strong",
  "b",
  "em",
  "i",
  "u",
  "s",
  "del",
  "code",
  "pre",
  "blockquote",
  "ul",
  "ol",
  "li",
  "hr",
  "table",
  "thead",
  "tbody",
  "tr",
  "th",
  "td",
  "a",
  "span",
];

const ALLOWED_ATTR = ["href", "target", "rel", "title", "colspan", "rowspan"];

function sanitizeLinkAttributes(node: Element): void {
  if (node.tagName !== "A") return;
  const href = node.getAttribute("href");
  let allowed = false;
  if (href !== null) {
    try {
      const parsed = new URL(href.trim());
      allowed = ALLOWED_LINK_PROTOCOLS.has(parsed.protocol);
    } catch {
      allowed = false;
    }
    if (!allowed) {
      node.removeAttribute("href");
    }
  }
  if (allowed) {
    node.setAttribute("target", "_blank");
    node.setAttribute("rel", "noopener noreferrer");
  } else {
    node.removeAttribute("target");
    node.removeAttribute("rel");
  }
}

/** Parse markdown into sanitized HTML for safe rendering in CV views. */
export function renderMarkdownHtml(raw: string): SanitizedHtml {
  if (!raw) return "" as SanitizedHtml;
  const parsedHtml = marked.parse(raw, { async: false, gfm: true, breaks: true });
  const canHook =
    typeof DOMPurify.addHook === "function" && typeof DOMPurify.removeHook === "function";
  if (canHook) {
    DOMPurify.addHook("afterSanitizeAttributes", sanitizeLinkAttributes);
  }
  try {
    return DOMPurify.sanitize(parsedHtml, {
      ALLOWED_TAGS,
      ALLOWED_ATTR,
      ALLOW_ARIA_ATTR: false,
      ALLOW_DATA_ATTR: false,
    }) as SanitizedHtml;
  } finally {
    if (canHook) {
      DOMPurify.removeHook("afterSanitizeAttributes", sanitizeLinkAttributes);
    }
  }
}
