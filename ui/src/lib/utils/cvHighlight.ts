import type { SanitizedHtml } from "./markdown";

export const INACTIVE_MATCH_CLASS = "rounded-xs px-0.5 bg-yellow/30 text-yellow";
export const ACTIVE_MATCH_CLASS = "rounded-xs px-0.5 bg-peach font-bold text-on-accent";

export interface CvHighlightResult {
  html: SanitizedHtml;
  total: number;
}

/**
 * Builds a case-insensitive regex matching quoted phrases and unquoted tokens
 * from a CV search query, or null if the query has no searchable terms.
 */
export function buildCvHighlightRegex(query: string): RegExp | null {
  const patterns: string[] = [];
  let rest = query.trim();

  while (rest.length > 0) {
    if (rest.startsWith('"')) {
      const closeIdx = rest.indexOf('"', 1);
      if (closeIdx !== -1) {
        const phraseWords = rest
          .slice(1, closeIdx)
          .trim()
          .split(/\s+/)
          .filter((w) => w.length > 0)
          .map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
        if (phraseWords.length > 0) {
          patterns.push(phraseWords.join("\\s+"));
        }
        rest = rest.slice(closeIdx + 1).trimStart();
        continue;
      }
      rest = rest.slice(1).trimStart();
      continue;
    }

    const nextQuote = rest.indexOf('"');
    const unquoted = nextQuote === -1 ? rest : rest.slice(0, nextQuote);
    for (const tok of unquoted.trim().split(/\s+/)) {
      if (tok.length > 0) {
        patterns.push(tok.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
      }
    }
    rest = nextQuote === -1 ? "" : rest.slice(nextQuote).trimStart();
  }

  if (patterns.length === 0) return null;
  return new RegExp(`(${patterns.join("|")})`, "gi");
}

/**
 * Walks text nodes inside sanitized CV HTML and wraps search matches in
 * `<mark data-cv-match-idx="...">` elements.
 */
export function highlightSanitizedCvHtml(
  sanitizedHtml: SanitizedHtml,
  query: string
): CvHighlightResult {
  if (!sanitizedHtml) {
    return { html: "" as SanitizedHtml, total: 0 };
  }
  const re = buildCvHighlightRegex(query);
  if (!re || typeof document === "undefined") {
    return { html: sanitizedHtml, total: 0 };
  }

  const template = document.createElement("template");
  template.innerHTML = sanitizedHtml;

  const walker = document.createTreeWalker(template.content, NodeFilter.SHOW_TEXT, {
    acceptNode(node) {
      const parentTag = node.parentElement?.tagName;
      if (parentTag === "SCRIPT" || parentTag === "STYLE") {
        return NodeFilter.FILTER_REJECT;
      }
      return node.nodeValue ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT;
    },
  });

  const textNodes: Text[] = [];
  while (walker.nextNode()) {
    textNodes.push(walker.currentNode as Text);
  }

  let count = 0;
  for (const textNode of textNodes) {
    const text = textNode.nodeValue ?? "";
    re.lastIndex = 0;
    let last = 0;
    let m: RegExpExecArray | null;
    let fragment: DocumentFragment | null = null;

    while ((m = re.exec(text)) !== null) {
      if (m[0].length === 0) {
        re.lastIndex++;
        continue;
      }
      if (!fragment) {
        fragment = document.createDocumentFragment();
      }
      if (m.index > last) {
        fragment.appendChild(document.createTextNode(text.slice(last, m.index)));
      }
      const mark = document.createElement("mark");
      mark.dataset.cvMatchIdx = String(count);
      mark.className = INACTIVE_MATCH_CLASS;
      mark.textContent = m[0];
      fragment.appendChild(mark);
      count++;
      last = re.lastIndex;
    }

    if (fragment) {
      if (last < text.length) {
        fragment.appendChild(document.createTextNode(text.slice(last)));
      }
      textNode.replaceWith(fragment);
    }
  }

  return { html: template.innerHTML as SanitizedHtml, total: count };
}
