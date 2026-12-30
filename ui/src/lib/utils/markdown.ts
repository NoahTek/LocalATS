import DOMPurify from "dompurify";
import { marked } from "marked";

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

let hooksRegistered = false;

function ensurePurifyHooks() {
  if (hooksRegistered || typeof DOMPurify.addHook !== "function") return;
  DOMPurify.addHook("afterSanitizeAttributes", (node) => {
    if (node.tagName === "A") {
      const href = node.getAttribute("href");
      if (href !== null) {
        let allowed = false;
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
      node.setAttribute("target", "_blank");
      node.setAttribute("rel", "noopener noreferrer");
    }
  });
  hooksRegistered = true;
}

/** Parse markdown into sanitized HTML for safe rendering in CV views. */
export function renderMarkdownHtml(raw: string): string {
  if (!raw) return "";
  ensurePurifyHooks();
  const parsedHtml = marked.parse(raw, { async: false, gfm: true, breaks: true });
  return DOMPurify.sanitize(parsedHtml, {
    ALLOWED_TAGS,
    ALLOWED_ATTR,
    ALLOW_ARIA_ATTR: false,
    ALLOW_DATA_ATTR: false,
  });
}
