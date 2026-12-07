import {
  api,
  isTauri,
  type CommitResumeItem,
  type IngestBatchResult,
  type PreviewIngestResult,
} from "../api";
import {
  isSingleIngestableName,
  isSupportedResumeName,
  toAutoCommitItems,
  toEditablePreviewItems,
} from "../store-types";
import type { AtsStoreContext } from "./context";

async function withIngestProgress<T>(
  ctx: AtsStoreContext,
  message: string,
  fn: () => Promise<T>
): Promise<T> {
  ctx.ingesting = true;
  ctx.ingestingMessage = message;
  try {
    return await fn();
  } finally {
    ctx.ingesting = false;
    ctx.ingestingMessage = null;
  }
}

async function handlePreviewResult(ctx: AtsStoreContext, preview: PreviewIngestResult) {
  const editableItems = toEditablePreviewItems(preview);

  if (ctx.skipReviewOnMultiIngest) {
    const autoCommit = toAutoCommitItems(editableItems);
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

  ctx.reviewModal = {
    items: editableItems,
    errors: preview.errors,
  };
}

async function finalizeBatchIngest(
  ctx: AtsStoreContext,
  res: IngestBatchResult
): Promise<IngestBatchResult> {
  await ctx.refreshTalentPool();
  if (res.ingested.length > 0) {
    await ctx.selectCandidate(res.ingested[0].profile.id);
    ctx.currentTab = "talent_pool";
  }

  if (res.errors.length > 0 && res.ingested.length === 0) {
    ctx.showNotice("error", `Failed to ingest resume: ${res.errors[0]}`);
  } else if (res.errors.length > 0) {
    ctx.showNotice(
      "info",
      `Ingested ${res.ingested.length} resume(s) with ${res.errors.length} error(s).`
    );
  } else {
    ctx.showNotice("success", `Ingested ${res.ingested.length} resume(s) into Talent Pool.`);
  }
  return res;
}

async function previewOrIngest<T>(
  ctx: AtsStoreContext,
  items: T[],
  getName: (item: T) => string,
  singleIngest: (supported: T[]) => Promise<unknown>,
  previewFn: (supported: T[]) => Promise<PreviewIngestResult>,
  verb: string
) {
  const supported = items.filter((item) => isSupportedResumeName(getName(item)));
  if (supported.length === 0) {
    ctx.showNotice("info", "No supported resume files selected (PDF, DOCX, DOC, or ZIP).");
    return;
  }
  const hasZip = supported.some((item) => getName(item).toLowerCase().endsWith(".zip"));
  if (supported.length === 1 && !hasZip) {
    await singleIngest(supported);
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

async function ingestBatch<T>(
  ctx: AtsStoreContext,
  items: T[],
  getName: (item: T) => string,
  ingestFn: (supported: T[]) => Promise<IngestBatchResult>
): Promise<IngestBatchResult | null> {
  const supported = items.filter((item) => isSingleIngestableName(getName(item)));
  if (supported.length === 0) {
    ctx.showNotice("info", "No supported resume files selected.");
    return null;
  }
  return withIngestProgress(
    ctx,
    `Ingesting ${supported.length} resume${supported.length === 1 ? "" : "s"}...`,
    () =>
      ctx.runAction("Resume ingestion failed", async () =>
        finalizeBatchIngest(ctx, await ingestFn(supported))
      )
  );
}

export async function handleResumeFiles(ctx: AtsStoreContext, paths: string[]) {
  await previewOrIngest(
    ctx,
    paths,
    (p) => p,
    (s) => ingestResumes(ctx, s),
    (s) => api.previewIngestResumes(s),
    "Extracting"
  );
}

export async function handleResumeFileObjects(ctx: AtsStoreContext, files: File[]) {
  await previewOrIngest(
    ctx,
    files,
    (f) => f.name,
    (s) => ingestResumeFiles(ctx, s),
    (s) => api.previewIngestResumeFiles(s),
    "Uploading"
  );
}

export async function commitReviewedIngest(
  ctx: AtsStoreContext,
  items: CommitResumeItem[],
  source: string | null,
  jobId: number | null
) {
  await withIngestProgress(
    ctx,
    `Saving ${items.length} resume${items.length === 1 ? "" : "s"} to Talent Pool...`,
    () =>
      ctx.runAction("Batch ingest failed", async () => {
        const res = await api.commitIngestResumes(items, source, jobId);
        ctx.reviewModal = null;
        await Promise.all([ctx.refreshBoard(), ctx.refreshTalentPool()]);
        if (res.ingested.length > 0) {
          await ctx.selectCandidate(res.ingested[0].profile.id);
          ctx.currentTab = jobId ? "pipeline" : "talent_pool";
        }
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
          res.errors.length > 0 && res.ingested.length === 0 ? "error" : "success",
          summary || "Batch ingest complete."
        );
      })
  );
}

export async function ingestResumes(
  ctx: AtsStoreContext,
  paths: string[]
): Promise<IngestBatchResult | null> {
  return ingestBatch(ctx, paths, (p) => p, (s) => api.ingestResumes(s));
}

export async function ingestResumeFiles(
  ctx: AtsStoreContext,
  files: File[]
): Promise<IngestBatchResult | null> {
  return ingestBatch(ctx, files, (f) => f.name, (s) => api.ingestResumeFiles(s));
}

export async function openResumeDialog(ctx: AtsStoreContext) {
  try {
    if (isTauri) {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const selected = await open({
        title: "Select Resumes (PDF, DOCX, DOC, ZIP)",
        multiple: true,
        filters: [
          { name: "Resumes & Archives", extensions: ["pdf", "docx", "doc", "zip"] },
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
    input.accept = ".pdf,.docx,.doc,.zip";
    input.className = "hidden";
    input.onchange = () => {
      const picked = Array.from(input.files ?? []);
      input.remove();
      if (picked.length > 0) {
        void handleResumeFileObjects(ctx, picked);
      }
    };
    document.body.appendChild(input);
    input.click();
  } catch (e) {
    ctx.showNotice("error", `Could not open file picker: ${String(e)}`);
  }
}
