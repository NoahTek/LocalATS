import {
  api,
  isTauri,
  type CommitResumeItem,
  type PreviewIngestResult,
} from "../api";
import { formatError } from "../format";
import {
  isSupportedResumeName,
  toAutoCommitItems,
  toEditablePreviewItems,
} from "../store-types";
import type { AtsStoreContext } from "./context";

const ingestProgressDepth = new WeakMap<AtsStoreContext, number>();

async function withIngestProgress<T>(
  ctx: AtsStoreContext,
  message: string,
  fn: () => Promise<T>
): Promise<T> {
  const nextDepth = (ingestProgressDepth.get(ctx) ?? 0) + 1;
  ingestProgressDepth.set(ctx, nextDepth);
  ctx.ingesting = true;
  ctx.ingestingMessage = message;
  try {
    return await fn();
  } finally {
    const remaining = Math.max(0, (ingestProgressDepth.get(ctx) ?? 1) - 1);
    if (remaining === 0) {
      ingestProgressDepth.delete(ctx);
      ctx.ingesting = false;
      ctx.ingestingMessage = null;
    } else {
      ingestProgressDepth.set(ctx, remaining);
    }
  }
}

async function handlePreviewResult(ctx: AtsStoreContext, preview: PreviewIngestResult) {
  const editableItems = toEditablePreviewItems(preview);

  if (ctx.skipReviewOnMultiIngest) {
    const autoCommit = toAutoCommitItems(editableItems);
    if (autoCommit.length === 0) {
      ctx.showNotice(
        "error",
        preview.errors[0] ?? "No resumes could be extracted from selection."
      );
      return;
    }
    await commitReviewedIngest(ctx, autoCommit, "bulk_sourcing", null);
    return;
  }

  if (editableItems.length === 0) {
    ctx.showNotice(
      "error",
      preview.errors[0] ?? "No resumes could be extracted from selection."
    );
    return;
  }

  ctx.pendingReview = {
    items: editableItems,
    errors: preview.errors,
  };
  ctx.showNotice(
    "info",
    `${editableItems.length} resume${editableItems.length === 1 ? "" : "s"} parsed and ready to review in the sidebar.`
  );
}

async function previewIngest<T>(
  ctx: AtsStoreContext,
  items: T[],
  getName: (item: T) => string,
  previewFn: (supported: T[]) => Promise<PreviewIngestResult>,
  verb: string
) {
  const supported = items.filter((item) => isSupportedResumeName(getName(item)));
  if (supported.length === 0) {
    ctx.showNotice("info", "No supported resume files selected (PDF, DOCX, DOC, or ZIP).");
    return;
  }
  await withIngestProgress(
    ctx,
    `${verb} & parsing ${supported.length} item${supported.length === 1 ? "" : "s"}...`,
    () =>
      ctx.runAction("Resume preview failed", async () => {
        await handlePreviewResult(ctx, await previewFn(supported));
      })
  );
}

export async function handleResumeFiles(ctx: AtsStoreContext, paths: string[]) {
  await previewIngest(
    ctx,
    paths,
    (p) => p,
    (s) => api.previewIngestResumes(s),
    "Extracting"
  );
}

export async function handleResumeFileObjects(ctx: AtsStoreContext, files: File[]) {
  await previewIngest(
    ctx,
    files,
    (f) => f.name,
    (s) => api.previewIngestResumeFiles(s),
    "Uploading"
  );
}

export async function commitReviewedIngest(
  ctx: AtsStoreContext,
  items: CommitResumeItem[],
  source: string | null,
  jobId: string | null
) {
  await withIngestProgress(
    ctx,
    `Saving ${items.length} resume${items.length === 1 ? "" : "s"} to Talent Pool...`,
    () =>
      ctx.runAction("Batch ingest failed", async () => {
        const res = await api.commitIngestResumes(items, source, jobId);
        const failedCompletely = res.errors.length > 0 && res.ingested.length === 0;
        if (!failedCompletely) {
          ctx.reviewModal = null;
          ctx.pendingReview = null;
        }
        await Promise.all([ctx.refreshBoard(), ctx.refreshTalentPool(), ctx.refreshTags()]);
        const summary = [
          res.created > 0 ? `${res.created} created` : null,
          res.updated > 0 ? `${res.updated} updated` : null,
          res.skipped > 0 ? `${res.skipped} duplicate(s) skipped` : null,
          res.submitted > 0 ? `${res.submitted} submitted` : null,
          res.errors.length > 0 ? `${res.errors.length} error(s)` : null,
        ]
          .filter(Boolean)
          .join(" • ");
        ctx.showNotice(
          failedCompletely ? "error" : "success",
          summary || "Batch ingest complete."
        );
      })
  );
}

export function openPendingReview(ctx: AtsStoreContext) {
  if (!ctx.pendingReview) return;
  ctx.reviewModal = ctx.pendingReview;
}

export function dismissPendingReview(ctx: AtsStoreContext) {
  ctx.pendingReview = null;
  ctx.reviewModal = null;
}

export async function openResumeDialog(ctx: AtsStoreContext) {
  try {
    if (isTauri) {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const selected = await open({
        title: "Select Resumes (PDF, DOCX, DOC, ZIP)",
        multiple: true,
        filters: [
          { name: "Resumes & Archives", extensions: ["pdf", "docx", "doc", "rtf", "zip"] },
        ],
      });
      if (!selected) return;
      const paths = Array.isArray(selected) ? selected : [selected];
      await handleResumeFiles(ctx, paths);
      return;
    }

    if (ctx.fileInputEl) {
      ctx.fileInputEl.value = "";
      ctx.fileInputEl.click();
      return;
    }

    const input = document.createElement("input");
    input.type = "file";
    input.multiple = true;
    input.accept = ".pdf,.docx,.doc,.rtf,.zip";
    input.className = "hidden";
    const cleanup = () => {
      input.remove();
    };
    input.addEventListener("cancel", cleanup, { once: true });
    input.addEventListener(
      "change",
      () => {
        const picked = Array.from(input.files ?? []);
        cleanup();
        if (picked.length > 0) {
          void handleResumeFileObjects(ctx, picked);
        }
      },
      { once: true }
    );
    document.body.appendChild(input);
    input.click();
  } catch (e) {
    ctx.showNotice("error", `Could not open file picker: ${formatError(e)}`);
  }
}
