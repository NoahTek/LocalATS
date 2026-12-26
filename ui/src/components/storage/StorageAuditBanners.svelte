<script lang="ts">
  import { AlertTriangle, CheckCircle2, Loader2, Wrench, X } from "@lucide/svelte";
  import {
    isTauri,
    type StorageAuditReport,
    type StorageRepairEntry,
    type StorageRepairReport,
  } from "../../lib/api";
  import { formatBytes } from "../../lib/format";
  import { AUDIT_STATUS_LABELS } from "./utils";

  let {
    auditReports,
    auditHasIssues,
    orphanedCount,
    repairingStorage,
    auditingStorage,
    syncBusy,
    repairReport,
    repairEntries,
    onOpenRepairModal,
    onClearAuditReports,
    onClearRepairReport,
  }: {
    auditReports: { scope: "local" | "server"; label: string; report: StorageAuditReport }[];
    auditHasIssues: boolean;
    orphanedCount: number;
    repairingStorage: boolean;
    auditingStorage: boolean;
    syncBusy: boolean;
    repairReport: StorageRepairReport | null;
    repairEntries: StorageRepairEntry[];
    onOpenRepairModal: () => void;
    onClearAuditReports: () => void;
    onClearRepairReport: () => void;
  } = $props();
</script>

{#if auditReports.length > 0}
  <div
    class={`rounded-lg border px-4 py-3 text-xs ${
      auditHasIssues ? "border-yellow/40 bg-yellow/8" : "border-green/40 bg-green/8"
    }`}
  >
    <div class="flex items-center justify-between gap-2">
      <div class="flex items-center gap-2 font-medium text-text">
        {#if auditHasIssues}
          <AlertTriangle class="size-4 shrink-0 text-yellow" />
          <span>Disk verification found issues</span>
        {:else}
          <CheckCircle2 class="size-4 shrink-0 text-green" />
          <span>Disk verification passed</span>
        {/if}
      </div>
      <div class="flex shrink-0 items-center gap-2">
        {#if auditHasIssues}
          <button
            type="button"
            disabled={repairingStorage ||
              auditingStorage ||
              syncBusy ||
              (!isTauri && orphanedCount === 0)}
            title={!isTauri && orphanedCount === 0
              ? "No server orphans to clean up; cross-side repair requires the desktop app"
              : undefined}
            onclick={onOpenRepairModal}
            class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-yellow/40 bg-yellow/10 px-2.5 py-1 text-xs font-medium text-yellow transition hover:bg-yellow/20 disabled:cursor-not-allowed disabled:opacity-60"
          >
            {#if repairingStorage}
              <Loader2 class="size-3.5 animate-spin" />
            {:else}
              <Wrench class="size-3.5" />
            {/if}
            <span>Auto-Repair</span>
          </button>
        {/if}
        <button
          type="button"
          aria-label="Dismiss audit results"
          onclick={onClearAuditReports}
          class="cursor-pointer rounded p-0.5 text-subtext-0 hover:text-text"
        >
          <X class="size-3.5" />
        </button>
      </div>
    </div>

    <div class="mt-2.5 space-y-3">
      {#each auditReports as { scope, label, report } (scope)}
        {@const problemEntries = report.entries.filter((e) => e.status !== "present")}
        <div class="rounded-md border border-surface-0 bg-mantle/80 px-3 py-2">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <span class="text-[0.6875rem] font-semibold tracking-wide text-text uppercase">
              {label}
            </span>
            <div class="flex flex-wrap items-center gap-3 text-[0.6875rem]">
              <span class="text-green">{report.present_count} verified</span>
              <span class={report.missing_count > 0 ? "font-medium text-red" : "text-overlay-0"}>
                {report.missing_count} missing
              </span>
              <span class={report.mismatch_count > 0 ? "font-medium text-yellow" : "text-overlay-0"}>
                {report.mismatch_count} mismatched
              </span>
              <span class={report.orphaned_count > 0 ? "font-medium text-yellow" : "text-overlay-0"}>
                {report.orphaned_count} orphaned
              </span>
            </div>
          </div>

          {#if problemEntries.length > 0}
            <ul class="mt-2 divide-y divide-surface-0 border-t border-surface-0 pt-1 text-[0.6875rem]">
              {#each problemEntries as entry (`${scope}:${entry.kind}:${entry.id}`)}
                {@const statusMeta = AUDIT_STATUS_LABELS[entry.status]}
                <li class="flex flex-wrap items-center justify-between gap-2 py-1">
                  <div class="flex min-w-0 items-center gap-2">
                    <span
                      class={`inline-flex shrink-0 items-center rounded px-1.5 py-0.5 text-[0.625rem] font-semibold tracking-wide uppercase ${statusMeta.badgeClass}`}
                    >
                      {statusMeta.label}
                    </span>
                    <span class="truncate font-medium text-text" title={entry.file_name}>
                      {entry.file_name}
                    </span>
                    {#if entry.parent_label}
                      <span class="truncate text-overlay-0">({entry.parent_label})</span>
                    {/if}
                  </div>
                  {#if entry.status === "size_mismatch" && entry.actual_size !== null}
                    <span class="shrink-0 font-mono text-overlay-0">
                      {formatBytes(entry.actual_size)} / {formatBytes(entry.expected_size)}
                    </span>
                  {:else if entry.status === "sha256_mismatch"}
                    <span class="shrink-0 font-mono text-overlay-0">
                      SHA-256 mismatch
                    </span>
                  {/if}
                </li>
              {/each}
            </ul>
          {/if}

          {#if report.orphaned_files.length > 0}
            <div class="mt-2 border-t border-surface-0 pt-2">
              <div class="mb-1 text-[0.625rem] font-semibold tracking-wide text-overlay-0 uppercase">
                Orphaned files
              </div>
              <ul class="space-y-1 text-[0.6875rem]">
                {#each report.orphaned_files as orphan (`${scope}:orphan:${orphan.kind}:${orphan.path}`)}
                  <li class="flex items-center justify-between gap-2">
                    <div class="flex min-w-0 items-center gap-2">
                      <span class="inline-flex shrink-0 items-center rounded border border-yellow/30 bg-yellow/15 px-1.5 py-0.5 text-[0.625rem] font-semibold tracking-wide text-yellow uppercase">
                        Orphaned
                      </span>
                      <span class="truncate font-medium text-text" title={orphan.path}>
                        {orphan.file_name}
                      </span>
                      <span class="truncate font-mono text-overlay-0" title={orphan.path}>
                        {orphan.path}
                      </span>
                    </div>
                    <span class="shrink-0 font-mono text-overlay-0">
                      {formatBytes(orphan.file_size)}
                    </span>
                  </li>
                {/each}
              </ul>
            </div>
          {/if}
        </div>
      {/each}
    </div>
  </div>
{/if}

{#if repairReport}
  {@const repairedCount = repairReport.repaired.length}
  {@const skippedCount = repairReport.skipped.length}
  {@const unrepairableCount = repairReport.unrepairable.length}
  {@const failedCount = repairReport.failed.length}
  <div
    class={`rounded-lg border px-4 py-2.5 text-xs ${
      failedCount > 0
        ? "border-red/40 bg-red/10 text-red"
        : unrepairableCount > 0 || skippedCount > 0
          ? "border-yellow/40 bg-yellow/10 text-yellow"
          : "border-green/40 bg-green/10 text-green"
    }`}
  >
    <div class="flex items-center justify-between gap-2">
      <div class="flex items-center gap-2 font-medium">
        {#if failedCount > 0 || unrepairableCount > 0}
          <AlertTriangle class="size-4 shrink-0" />
        {:else}
          <CheckCircle2 class="size-4 shrink-0" />
        {/if}
        <span>
          Storage repair: {repairedCount} repaired, {skippedCount} skipped, {unrepairableCount} unrepairable, {failedCount} failed
        </span>
      </div>
      <button
        type="button"
        aria-label="Dismiss repair summary"
        onclick={onClearRepairReport}
        class="cursor-pointer rounded p-0.5 opacity-80 hover:opacity-100"
      >
        <X class="size-3.5" />
      </button>
    </div>

    {#if repairEntries.length > 0}
      <ul class="mt-2 max-h-48 space-y-1 overflow-y-auto border-t border-current/15 pt-2 text-[0.6875rem] text-subtext-1">
        {#each repairEntries as entry, i (`${entry.outcome}:${entry.scope}:${entry.kind}:${entry.id ?? entry.file_name}:${i}`)}
          <li class="flex flex-wrap items-baseline gap-x-1.5 gap-y-0.5">
            <span
              class={`inline-flex shrink-0 items-center rounded px-1.5 py-0.5 text-[0.625rem] font-semibold tracking-wide uppercase ${
                entry.outcome === "repaired"
                  ? "bg-green/15 text-green border border-green/30"
                  : entry.outcome === "failed"
                    ? "bg-red/15 text-red border border-red/30"
                    : "bg-yellow/15 text-yellow border border-yellow/30"
              }`}
            >
              {entry.outcome}
            </span>
            <span class="font-medium text-text">{entry.file_name}</span>
            <span class="text-overlay-0">({entry.scope} · {entry.action})</span>
            {#if entry.error}
              <span class="text-red">— {entry.error}</span>
            {:else if entry.reason}
              <span class="text-subtext-0">— {entry.reason}</span>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  </div>
{/if}
