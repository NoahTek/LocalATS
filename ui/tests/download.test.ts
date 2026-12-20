import test from "node:test";
import assert from "node:assert/strict";
import { fetchAndOpenOrDownload } from "../src/lib/download.ts";

interface MockWindow {
  opener: unknown;
  closed: boolean;
  location: { href: string };
  closeCalls: number;
  close(): void;
}

function createMockWindow(): MockWindow {
  const win: MockWindow = {
    opener: { from: "parent" },
    closed: false,
    location: { href: "" },
    closeCalls: 0,
    close() {
      win.closed = true;
      win.closeCalls += 1;
    },
  };
  return win;
}

function installDomMocks(openImpl: (url?: string, target?: string) => unknown) {
  const originalWindow = Object.getOwnPropertyDescriptor(globalThis, "window");
  const originalDocument = Object.getOwnPropertyDescriptor(globalThis, "document");
  const originalCreateObjectURL = URL.createObjectURL;
  const originalRevokeObjectURL = URL.revokeObjectURL;
  const originalSetTimeout = globalThis.setTimeout;

  const openCalls: Array<{ url: string | undefined; target: string | undefined }> = [];
  const createdLinks: Array<{
    href: string;
    download: string;
    clicked: boolean;
    removed: boolean;
  }> = [];

  const mockWindow = {
    open(url?: string, target?: string) {
      openCalls.push({ url, target });
      return openImpl(url, target);
    },
  };

  const mockDocument = {
    body: {
      appendChild() {},
    },
    createElement(tag: string) {
      assert.equal(tag, "a");
      const link = {
        href: "",
        download: "",
        clicked: false,
        removed: false,
        click() {
          link.clicked = true;
        },
        remove() {
          link.removed = true;
        },
      };
      createdLinks.push(link);
      return link;
    },
  };

  Object.defineProperty(globalThis, "window", { value: mockWindow, configurable: true });
  Object.defineProperty(globalThis, "document", { value: mockDocument, configurable: true });
  URL.createObjectURL = () => "blob:mock-url";
  URL.revokeObjectURL = () => {};
  // Prevent dangling timers from keeping node --test alive
  globalThis.setTimeout = (() => 0) as unknown as typeof globalThis.setTimeout;

  const restore = () => {
    if (originalWindow) {
      Object.defineProperty(globalThis, "window", originalWindow);
    } else {
      delete (globalThis as { window?: unknown }).window;
    }
    if (originalDocument) {
      Object.defineProperty(globalThis, "document", originalDocument);
    } else {
      delete (globalThis as { document?: unknown }).document;
    }
    URL.createObjectURL = originalCreateObjectURL;
    URL.revokeObjectURL = originalRevokeObjectURL;
    globalThis.setTimeout = originalSetTimeout;
  };

  return { openCalls, createdLinks, restore };
}

test("fetchAndOpenOrDownload pre-opens a blank tab synchronously and clears opener before fetchBlob resolves", async () => {
  const tab = createMockWindow();
  const { openCalls, restore } = installDomMocks(() => tab);

  try {
    let resolveBlob!: (blob: Blob) => void;
    const fetchPromise = new Promise<Blob>((resolve) => {
      resolveBlob = resolve;
    });

    const promise = fetchAndOpenOrDownload(() => fetchPromise, "jd.pdf", true);

    // Synchronously opened before fetchBlob() resolves
    assert.deepEqual(openCalls, [{ url: "", target: "_blank" }]);
    assert.equal(tab.opener, null);
    assert.equal(tab.location.href, "");

    resolveBlob(new Blob(["hello"], { type: "application/pdf" }));
    await promise;

    assert.equal(tab.location.href, "blob:mock-url");
    assert.equal(tab.closeCalls, 0);
  } finally {
    restore();
  }
});

test("fetchAndOpenOrDownload closes the pre-opened tab when fetchBlob rejects", async () => {
  const tab = createMockWindow();
  const { restore } = installDomMocks(() => tab);

  try {
    const boom = new Error("fetch failed");
    await assert.rejects(
      () => fetchAndOpenOrDownload(() => Promise.reject(boom), "jd.pdf", true),
      boom,
    );
    assert.equal(tab.closed, true);
    assert.equal(tab.closeCalls, 1);
  } finally {
    restore();
  }
});

test("fetchAndOpenOrDownload falls back to <a download> when window.open returns null", async () => {
  const { openCalls, createdLinks, restore } = installDomMocks(() => null);

  try {
    await fetchAndOpenOrDownload(
      () => Promise.resolve(new Blob(["hello"], { type: "application/pdf" })),
      "jd.pdf",
      true,
    );

    assert.deepEqual(openCalls, [{ url: "", target: "_blank" }]);
    assert.equal(createdLinks.length, 1);
    assert.equal(createdLinks[0].href, "blob:mock-url");
    assert.equal(createdLinks[0].download, "jd.pdf");
    assert.equal(createdLinks[0].clicked, true);
    assert.equal(createdLinks[0].removed, true);
  } finally {
    restore();
  }
});
