import DOMPurify from "dompurify";
import { marked } from "marked";

/** Parse markdown into sanitized HTML for safe rendering in CV views. */
export function renderMarkdownHtml(raw: string): string {
  if (!raw) return "";
  const parsedHtml = marked.parse(raw, { async: false, gfm: true, breaks: true });
  return DOMPurify.sanitize(parsedHtml);
}
