<script lang="ts">
  import {
    ArrowRight,
    BriefcaseBusiness,
    Calendar,
    Check,
    ChevronDown,
    ChevronUp,
    Copy,
    ExternalLink,
    FileText,
    Loader2,
    Mail,
    Pencil,
    Phone,
    Plus,
    RotateCw,
    Search,
    Send,
    Star,
    Tag,
    Trash2,
    UserRound,
    X,
  } from "@lucide/svelte";
  import { formatDate, formatSize, parseTags } from "../lib/format";
  import { ats, type InspectorTab } from "../lib/state.svelte";
  import NotesLog from "./NotesLog.svelte";

  let copiedCv = $state(false);
  let selectedResumeIndex = $state(0);

  // Inline profile edit state
  let editingProfile = $state(false);
  let savingProfile = $state(false);
  let confirmDeleteCandidate = $state(false);
  let confirmDeleteSubmissionId = $state<number | null>(null);
  let confirmDeleteResumeId = $state<number | null>(null);
  let editFirstName = $state("");
  let editLastName = $state("");
  let editTitle = $state("");
  let editCompany = $state("");
  let editEmail = $state("");
  let editPhone = $state("");
  let editLinkedin = $state("");
  let editSource = $state("direct");
  let editProfileNotes = $state("");

  // Inline tag editor state
  let tagDraft = $state("");

  // In-CV search & highlight state
  let cvSearchOverride = $state<string | null>(null);
  let activeMatchIdx = $state(0);
  let cvPreRef = $state<HTMLPreElement | null>(null);

  const effectiveCvQuery = $derived(
    cvSearchOverride !== null ? cvSearchOverride : ats.searchQuery
  );

  const details = $derived(ats.selectedDetails);
  const profile = $derived(details?.profile ?? null);
  const resumes = $derived(details?.resumes ?? []);
  const notes = $derived(details?.notes ?? []);
  const submissions = $derived(details?.submissions ?? []);

  const activeResume = $derived(
    resumes[selectedResumeIndex] ?? resumes[0] ?? null
  );

  interface CvHighlightPart {
    text: string;
    match: boolean;
    matchIdx: number;
  }

  function buildCvHighlightRegex(query: string): RegExp | null {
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

  const cvHighlightResult = $derived.by(() => {
    const raw = activeResume?.raw_text || "";
    if (!raw) {
      return { parts: [] as CvHighlightPart[], total: 0 };
    }
    const re = buildCvHighlightRegex(effectiveCvQuery);
    if (!re) {
      return {
        parts: [{ text: raw, match: false, matchIdx: -1 }],
        total: 0,
      };
    }

    const parts: CvHighlightPart[] = [];
    let last = 0;
    let count = 0;
    let m: RegExpExecArray | null;
    while ((m = re.exec(raw)) !== null) {
      if (m[0].length === 0) {
        re.lastIndex++;
        continue;
      }
      if (m.index > last) {
        parts.push({ text: raw.slice(last, m.index), match: false, matchIdx: -1 });
      }
      parts.push({ text: m[0], match: true, matchIdx: count });
      count++;
      last = re.lastIndex;
    }
    if (last < raw.length) {
      parts.push({ text: raw.slice(last), match: false, matchIdx: -1 });
    }
    return { parts, total: count };
  });

  $effect(() => {
    void ats.selectedCandidateId;
    selectedResumeIndex = 0;
    copiedCv = false;
    editingProfile = false;
    confirmDeleteCandidate = false;
    tagDraft = "";
    cvSearchOverride = null;
    activeMatchIdx = 0;
  });

  $effect(() => {
    const total = cvHighlightResult.total;
    if (total === 0) {
      activeMatchIdx = 0;
    } else if (activeMatchIdx >= total) {
      activeMatchIdx = 0;
    }
  });

  function jumpToMatch(delta: number) {
    const total = cvHighlightResult.total;
    if (total === 0) return;
    activeMatchIdx = (activeMatchIdx + delta + total) % total;
    requestAnimationFrame(() => {
      const target = cvPreRef?.querySelector("[data-cv-match-active='true']");
      target?.scrollIntoView({ block: "center", behavior: "smooth" });
    });
  }

  function startEditProfile() {
    if (!profile) return;
    editFirstName = profile.first_name;
    editLastName = profile.last_name;
    editTitle = profile.current_title ?? "";
    editCompany = profile.current_company ?? "";
    editEmail = profile.email ?? "";
    editPhone = profile.phone ?? "";
    editLinkedin = profile.linkedin_url ?? "";
    editSource = profile.source || "direct";
    editProfileNotes = profile.notes ?? "";
    editingProfile = true;
    ats.inspectorTab = "summary";
  }

  $effect(() => {
    if (
      profile &&
      ats.pendingEditTarget?.kind === "candidate" &&
      ats.pendingEditTarget.id === profile.id
    ) {
      ats.pendingEditTarget = null;
      startEditProfile();
    }
  });

  async function saveProfileEdit(e: SubmitEvent) {
    e.preventDefault();
    if (!profile || !editFirstName.trim()) return;
    savingProfile = true;
    try {
      await ats.updateCandidate(profile.id, {
        first_name: editFirstName.trim(),
        last_name: editLastName.trim(),
        email: editEmail.trim() || null,
        phone: editPhone.trim() || null,
        linkedin_url: editLinkedin.trim() || null,
        current_title: editTitle.trim() || null,
        current_company: editCompany.trim() || null,
        source: editSource.trim() || "direct",
        tags: profile.tags,
        notes: editProfileNotes.trim() || null,
      });
      editingProfile = false;
    } finally {
      savingProfile = false;
    }
  }

  async function saveTagsList(nextTags: string[]) {
    if (!profile) return;
    await ats.updateCandidate(profile.id, {
      first_name: profile.first_name,
      last_name: profile.last_name,
      email: profile.email,
      phone: profile.phone,
      linkedin_url: profile.linkedin_url,
      current_company: profile.current_company,
      current_title: profile.current_title,
      source: profile.source,
      tags: nextTags.length > 0 ? nextTags.join(", ") : null,
      notes: profile.notes,
    });
  }

  async function addTag(e: SubmitEvent) {
    e.preventDefault();
    const raw = tagDraft.trim();
    if (!raw || !profile) return;
    const existing = parseTags(profile.tags);
    const additions = raw
      .split(",")
      .map((t) => t.trim())
      .filter((t) => t && !existing.some((x) => x.toLowerCase() === t.toLowerCase()));
    if (additions.length === 0) {
      tagDraft = "";
      return;
    }
    tagDraft = "";
    await saveTagsList([...existing, ...additions]);
  }

  async function removeTag(tagToRemove: string) {
    if (!profile) return;
    const next = parseTags(profile.tags).filter((t) => t !== tagToRemove);
    await saveTagsList(next);
  }

  function fullName(): string {
    if (!profile) return "";
    return `${profile.first_name} ${profile.last_name}`.trim();
  }

  function headline(): string {
    if (!profile) return "";
    if (profile.current_title && profile.current_company) {
      return `${profile.current_title} @ ${profile.current_company}`;
    }
    return profile.current_title ?? profile.current_company ?? "Candidate";
  }

  let reparsingCv = $state(false);
  let reparseEngine = $state("ocria-nano");

  function formatParseMethod(method: string | undefined): string {
    switch (method) {
      case "ocria-nano":
        return "OCRia-nano";
      case "tesseract":
        return "Tesseract";
      case "indra-ocr":
        return "Indra OCR";
      case "digital":
      case "off":
      default:
        return "Digital";
    }
  }

  async function reparseActiveCv() {
    if (!profile || !activeResume || reparsingCv) return;
    reparsingCv = true;
    try {
      await ats.reparseCandidateResume(profile.id, activeResume.id, reparseEngine);
      ats.showNotice("success", `Re-parsed ${activeResume.file_name} with ${reparseEngine}.`);
    } catch (e) {
      ats.showNotice("error", `Re-parse failed: ${String(e)}`);
    } finally {
      reparsingCv = false;
    }
  }

  async function copyCvText() {
    const text = activeResume?.raw_text;
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      copiedCv = true;
      setTimeout(() => (copiedCv = false), 2000);
    } catch {
      ats.showNotice("error", "Clipboard write failed.");
    }
  }

  const subTabs: { id: InspectorTab; label: string }[] = [
    { id: "summary", label: "Summary" },
    { id: "cv_text", label: "CV Text" },
    { id: "submissions", label: "Submissions" },
  ];
</script>

{#if !profile}
  <div class="flex flex-1 flex-col items-center justify-center gap-2 p-6 text-center">
    <div class="flex h-10 w-10 items-center justify-center rounded-full bg-surface-0 text-blue">
      <UserRound class="size-5" />
    </div>
    <h2 class="text-sm font-semibold text-text">No Candidate Selected</h2>
    <p class="text-xs leading-relaxed text-overlay-0">
      Click any candidate card in the Pipeline or Talent Pool to inspect their profile, extracted CV text, notes, and submissions.
    </p>
  </div>
{:else}
  <!-- Candidate Header -->
  <div class="border-b border-surface-0 bg-base p-4">
    <div class="flex items-start justify-between gap-2">
      <div class="min-w-0">
        <h2 class="truncate text-base font-bold text-rosewater">{fullName()}</h2>
        <p class="truncate text-xs text-subtext-0">{headline()}</p>
      </div>
      <div class="flex shrink-0 items-center gap-1.5">
        <button
          type="button"
          onclick={() => (editingProfile ? (editingProfile = false) : startEditProfile())}
          class="inline-flex cursor-pointer items-center gap-1 rounded-md border border-surface-1 bg-mantle px-2 py-1 text-[0.6875rem] font-medium text-subtext-1 hover:border-blue hover:text-blue"
          title="Edit candidate profile"
        >
          {#if editingProfile}
            <X class="size-3" />
            <span>Cancel</span>
          {:else}
            <Pencil class="size-3" />
            <span>Edit</span>
          {/if}
        </button>
        {#if confirmDeleteCandidate}
          <button
            type="button"
            onclick={() => void ats.deleteCandidate(profile.id)}
            class="cursor-pointer rounded-md bg-red px-2 py-1 text-[0.6875rem] font-bold text-on-accent hover:brightness-110"
          >
            Confirm?
          </button>
        {:else}
          <button
            type="button"
            onclick={() => (confirmDeleteCandidate = true)}
            class="cursor-pointer rounded-md border border-surface-1 bg-mantle p-1.5 text-red hover:border-red/60 hover:bg-red/10"
            title="Delete candidate"
            aria-label="Delete candidate"
          >
            <Trash2 class="size-3.5" />
          </button>
        {/if}
        <button
          type="button"
          onclick={() =>
            ats.openCalendarEventModal({
              candidateProfileId: profile.id,
              candidateName: fullName(),
              jobId: ats.selectedJobId,
              clientId: ats.selectedClientId,
            })
          }
          class="inline-flex cursor-pointer items-center gap-1 rounded-md border border-surface-1 bg-surface-0 px-2.5 py-1 text-xs font-medium text-text transition hover:border-blue hover:text-blue"
          title="Schedule interview or follow-up"
        >
          <Calendar class="size-3" />
          <span>Schedule</span>
        </button>
        <button
          type="button"
          onclick={() => {
            ats.submitModal = {
              candidateId: profile.id,
              candidateName: fullName(),
            };
          }}
          class="inline-flex cursor-pointer items-center gap-1 rounded-md bg-green px-2.5 py-1 text-xs font-bold text-on-accent transition hover:brightness-110"
        >
          <Send class="size-3" />
          <span>Submit</span>
        </button>
      </div>
    </div>

    <!-- Sub-tabs -->
    <div class="mt-3 flex gap-1.5">
      {#each subTabs as tab (tab.id)}
        {@const active = ats.inspectorTab === tab.id}
        <button
          type="button"
          onclick={() => (ats.inspectorTab = tab.id)}
          class={`inline-flex cursor-pointer items-center gap-1.5 rounded-md border px-2.5 py-1 text-xs transition ${
            active
              ? "border-blue bg-surface-0 font-semibold text-blue"
              : "border-surface-0 bg-mantle text-subtext-0 hover:text-text"
          }`}
        >
          {#if tab.id === "summary"}
            <UserRound class="size-3" />
          {:else if tab.id === "cv_text"}
            <FileText class="size-3" />
          {:else}
            <BriefcaseBusiness class="size-3" />
          {/if}
          <span>
            {#if tab.id === "submissions"}
              Submissions ({submissions.length})
            {:else}
              {tab.label}
            {/if}
          </span>
        </button>
      {/each}
    </div>
  </div>

  <!-- Sub-tab Body -->
  <div class="flex-1 overflow-y-auto p-4">
    {#if ats.inspectorTab === "summary"}
      <div class="flex flex-col gap-4">
        {#if editingProfile}
          <form
            onsubmit={saveProfileEdit}
            class="flex flex-col gap-2 rounded-lg border border-blue/40 bg-base p-3 text-xs"
          >
            <div class="text-[0.6875rem] font-semibold tracking-wider text-blue uppercase">
              Edit Profile Details
            </div>
            <div class="grid grid-cols-2 gap-2">
              <input
                required
                bind:value={editFirstName}
                placeholder="First name *"
                class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
              />
              <input
                bind:value={editLastName}
                placeholder="Last name"
                class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
              />
              <input
                bind:value={editTitle}
                placeholder="Current title"
                class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
              />
              <input
                bind:value={editCompany}
                placeholder="Current company"
                class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
              />
              <input
                type="email"
                bind:value={editEmail}
                placeholder="Email"
                class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
              />
              <input
                bind:value={editPhone}
                placeholder="Phone"
                class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
              />
              <input
                bind:value={editLinkedin}
                placeholder="LinkedIn URL"
                class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
              />
              <select
                bind:value={editSource}
                class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
              >
                <option value="direct">direct</option>
                <option value="naukri">naukri</option>
                <option value="linkedin">linkedin</option>
                <option value="bulk_sourcing">bulk_sourcing</option>
                <option value="resume_ingestion">resume_ingestion</option>
                <option value="referral">referral</option>
              </select>
            </div>
            <textarea
              rows="2"
              bind:value={editProfileNotes}
              placeholder="Profile summary..."
              class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
            ></textarea>
            <div class="flex justify-end gap-2">
              <button
                type="button"
                onclick={() => (editingProfile = false)}
                class="cursor-pointer rounded bg-surface-0 px-2.5 py-1 text-[0.6875rem] font-medium text-text hover:bg-surface-1"
              >
                Cancel
              </button>
              <button
                type="submit"
                disabled={savingProfile || !editFirstName.trim()}
                class="cursor-pointer rounded bg-green px-3 py-1 text-[0.6875rem] font-bold text-on-accent hover:brightness-110 disabled:opacity-50"
              >
                {savingProfile ? "Saving..." : "Save Profile"}
              </button>
            </div>
          </form>
        {:else}
          <!-- Contact Info -->
          <div class="rounded-lg border border-surface-0 bg-base p-3 text-xs">
            <div class="mb-2 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
              Contact & Source
            </div>
            <dl class="space-y-1.5">
              <div class="flex items-center justify-between gap-2">
                <dt class="inline-flex items-center gap-1.5 text-overlay-0">
                  <Mail class="size-3" />
                  <span>Email</span>
                </dt>
                <dd class="select-all truncate text-subtext-1">{profile.email ?? "—"}</dd>
              </div>
              <div class="flex items-center justify-between gap-2">
                <dt class="inline-flex items-center gap-1.5 text-overlay-0">
                  <Phone class="size-3" />
                  <span>Phone</span>
                </dt>
                <dd class="select-all truncate text-subtext-1">{profile.phone ?? "—"}</dd>
              </div>
              <div class="flex items-center justify-between gap-2">
                <dt class="inline-flex items-center gap-1.5 text-overlay-0">
                  <ExternalLink class="size-3" />
                  <span>LinkedIn</span>
                </dt>
                <dd class="truncate text-blue">{profile.linkedin_url ?? "—"}</dd>
              </div>
              <div class="flex items-center justify-between gap-2">
                <dt class="inline-flex items-center gap-1.5 text-overlay-0">
                  <Tag class="size-3" />
                  <span>Source</span>
                </dt>
                <dd class="font-medium text-sky">{profile.source}</dd>
              </div>
              <div class="flex items-center justify-between gap-2">
                <dt class="text-overlay-0">Date Added</dt>
                <dd class="text-subtext-0">{formatDate(profile.created_at)}</dd>
              </div>
            </dl>
          </div>
        {/if}

        <!-- Skills -->
        <div>
          <div class="mb-1.5 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
            Skills & Tags
          </div>
          <div class="flex flex-wrap gap-1.5">
            {#each parseTags(profile.tags) as tag}
              <span class="inline-flex items-center gap-1 rounded bg-surface-0 px-2 py-0.5 text-xs text-blue">
                <span>{tag}</span>
                <button
                  type="button"
                  onclick={() => void removeTag(tag)}
                  class="cursor-pointer text-overlay-0 hover:text-red"
                  aria-label={`Remove ${tag}`}
                >
                  <X class="size-3" />
                </button>
              </span>
            {/each}
          </div>
          <form onsubmit={addTag} class="mt-2 flex gap-1.5">
            <input
              bind:value={tagDraft}
              placeholder="Add skill tags (comma-separated)..."
              class="flex-1 rounded border border-surface-1 bg-base px-2.5 py-1 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
            />
            <button
              type="submit"
              disabled={!tagDraft.trim()}
              class="inline-flex cursor-pointer items-center gap-1 rounded bg-surface-0 px-2.5 py-1 text-xs font-semibold text-blue hover:bg-surface-1 disabled:opacity-40"
            >
              <Plus class="size-3" />
              <span>Tag</span>
            </button>
          </form>
        </div>

        <!-- Resumes -->
        <div>
          <div class="mb-1.5 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
            Resumes ({resumes.length})
          </div>
          {#if resumes.length === 0}
            <p class="text-xs text-overlay-0">No resumes attached yet.</p>
          {:else}
            <div class="space-y-1.5">
              {#each resumes as resume (resume.id)}
                <div class="flex items-center justify-between gap-2 rounded-md border border-surface-0 bg-base px-3 py-2 text-xs">
                  <div class="flex min-w-0 items-center gap-2">
                    <FileText class="size-4 shrink-0 text-blue" />
                    <div class="min-w-0">
                      <div class="truncate font-medium text-text">{resume.file_name}</div>
                      <div class="text-[0.6875rem] text-overlay-0">
                        {formatSize(resume.file_size)}
                        {resume.file_size ? "•" : ""}
                        {formatDate(resume.uploaded_at)}
                      </div>
                    </div>
                  </div>
                  <button
                    type="button"
                    onclick={() => void ats.openResumeExternal(resume)}
                    class="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded bg-surface-0 px-2 py-1 text-[0.6875rem] font-semibold text-blue hover:bg-surface-1"
                  >
                    <span>Open</span>
                    <ExternalLink class="size-3" />
                  </button>
                </div>
              {/each}
            </div>
          {/if}
        </div>

        <!-- Profile Summary Note -->
        {#if profile.notes}
          <div class="rounded-lg border border-surface-0 bg-base p-3">
            <div class="mb-1 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
              Profile Summary
            </div>
            <p class="text-xs leading-relaxed text-subtext-1">{profile.notes}</p>
          </div>
        {/if}

        <!-- Recruiter Notes -->
        <NotesLog
          title="Recruiter Notes"
          placeholder="Add screening note, salary expectations, notice period..."
          entityKey={profile.id}
          {notes}
          submissions={submissions.map((s) => ({
            id: s.application_id,
            label: `${s.job_title} — ${s.client_name}`,
          }))}
          defaultSubmissionId={ats.currentTab === "pipeline" && ats.selectedJobId != null
            ? (submissions.find((s) => s.job_id === ats.selectedJobId)?.application_id ?? null)
            : null}
          enablePinning={true}
          onAdd={(content, jobApplicationId, pinned) =>
            ats.addQuickNote(profile.id, content, jobApplicationId, pinned)}
          onUpdate={(noteId, content, jobApplicationId, pinned) =>
            ats.updateNote(profile.id, noteId, content, jobApplicationId, pinned)}
          onDelete={(noteId) => ats.deleteNote(profile.id, noteId)}
        />
      </div>
    {:else if ats.inspectorTab === "cv_text"}
      {#if !activeResume}
        <div class="rounded-lg border border-dashed border-surface-0 p-6 text-center text-xs text-overlay-0">
          No resume attached for this candidate.
        </div>
      {:else}
        <div class="flex flex-col gap-3">
          <div class="flex flex-wrap items-center justify-between gap-2">
            {#if resumes.length > 1}
              <select
                bind:value={selectedResumeIndex}
                class="max-w-48 rounded border border-surface-1 bg-base px-2 py-1 text-xs text-text"
              >
                {#each resumes as r, i (r.id)}
                  <option value={i}>{r.file_name}</option>
                {/each}
              </select>
            {:else}
              <span class="truncate text-xs font-medium text-subtext-1">
                {activeResume.file_name}
              </span>
            {/if}

            <div class="flex items-center gap-1.5">
              <span class="whitespace-nowrap rounded bg-surface-0 px-1.5 py-0.5 text-[0.625rem] font-medium text-subtext-0">
                Parsed: {formatParseMethod(activeResume.parse_method)}
              </span>

              <div class="inline-flex items-center overflow-hidden rounded border border-surface-1 bg-base">
                <select
                  bind:value={reparseEngine}
                  disabled={reparsingCv}
                  aria-label="OCR model for re-parse"
                  class="bg-transparent px-1.5 py-1 text-[0.6875rem] text-text focus:outline-none"
                >
                  <option value="ocria-nano">OCRia-nano</option>
                  <option value="tesseract">Tesseract</option>
                  <option value="indra-ocr">Indra OCR</option>
                  <option value="off">Digital only</option>
                </select>
                <button
                  type="button"
                  disabled={reparsingCv}
                  onclick={() => void reparseActiveCv()}
                  title={reparsingCv ? "Re-parsing..." : "Re-parse CV with selected model"}
                  aria-label="Re-parse CV"
                  class="inline-flex cursor-pointer items-center justify-center border-l border-surface-1 bg-surface-0 p-1.5 text-text hover:bg-surface-1 disabled:opacity-50"
                >
                  {#if reparsingCv}
                    <Loader2 class="size-3.5 animate-spin text-blue" />
                  {:else}
                    <RotateCw class="size-3.5" />
                  {/if}
                </button>
              </div>

              <button
                type="button"
                onclick={() => void copyCvText()}
                title={copiedCv ? "Copied!" : "Copy CV text"}
                aria-label="Copy CV text"
                class="inline-flex cursor-pointer items-center justify-center rounded border border-surface-1 bg-base p-1.5 text-text hover:bg-surface-0"
              >
                {#if copiedCv}
                  <Check class="size-3.5 text-green" />
                {:else}
                  <Copy class="size-3.5" />
                {/if}
              </button>

              <button
                type="button"
                onclick={() => void ats.openResumeExternal(activeResume)}
                title="Open file"
                aria-label="Open file"
                class="inline-flex cursor-pointer items-center justify-center rounded bg-blue p-1.5 text-on-accent hover:brightness-110"
              >
                <ExternalLink class="size-3.5" />
              </button>

              {#if confirmDeleteResumeId === activeResume.id}
                <button
                  type="button"
                  onclick={() => {
                    confirmDeleteResumeId = null;
                    void ats.deleteResume(activeResume.id, profile.id);
                  }}
                  class="cursor-pointer rounded bg-red px-2 py-1 text-[0.6875rem] font-semibold text-on-accent hover:brightness-110"
                >
                  Confirm Delete
                </button>
                <button
                  type="button"
                  onclick={() => (confirmDeleteResumeId = null)}
                  class="cursor-pointer rounded border border-surface-1 bg-base px-2 py-1 text-[0.6875rem] text-subtext-0 hover:text-text"
                >
                  Cancel
                </button>
              {:else}
                <button
                  type="button"
                  onclick={() => (confirmDeleteResumeId = activeResume.id)}
                  title="Delete CV"
                  aria-label="Delete CV"
                  class="inline-flex cursor-pointer items-center justify-center rounded border border-surface-1 bg-base p-1.5 text-subtext-0 hover:border-red hover:text-red"
                >
                  <Trash2 class="size-3.5" />
                </button>
              {/if}
            </div>
          </div>

          <!-- In-CV Keyword Search & Highlight Bar -->
          <div class="flex items-center gap-1.5 rounded-md border border-surface-0 bg-base px-2.5 py-1.5 text-xs">
            <Search class="size-3.5 shrink-0 text-overlay-0" />
            <input
              type="text"
              value={effectiveCvQuery}
              oninput={(e) => {
                cvSearchOverride = (e.currentTarget as HTMLInputElement).value;
                activeMatchIdx = 0;
              }}
              onkeydown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  jumpToMatch(e.shiftKey ? -1 : 1);
                }
              }}
              placeholder="Highlight keywords in CV..."
              class="min-w-0 flex-1 bg-transparent text-xs text-text placeholder:text-overlay-0 focus:outline-none"
            />
            {#if effectiveCvQuery.trim()}
              <span class="shrink-0 text-[0.6875rem] text-subtext-0">
                {cvHighlightResult.total > 0
                  ? `${activeMatchIdx + 1}/${cvHighlightResult.total}`
                  : "0"}
              </span>
              <button
                type="button"
                disabled={cvHighlightResult.total === 0}
                onclick={() => jumpToMatch(-1)}
                class="cursor-pointer rounded bg-surface-0 p-1 text-text hover:bg-surface-1 disabled:opacity-40"
                title="Previous match"
                aria-label="Previous match"
              >
                <ChevronUp class="size-3" />
              </button>
              <button
                type="button"
                disabled={cvHighlightResult.total === 0}
                onclick={() => jumpToMatch(1)}
                class="cursor-pointer rounded bg-surface-0 p-1 text-text hover:bg-surface-1 disabled:opacity-40"
                title="Next match"
                aria-label="Next match"
              >
                <ChevronDown class="size-3" />
              </button>
              <button
                type="button"
                onclick={() => (cvSearchOverride = "")}
                class="cursor-pointer p-0.5 text-overlay-0 hover:text-text"
                title="Clear CV highlight"
                aria-label="Clear CV highlight"
              >
                <X class="size-3" />
              </button>
            {/if}
          </div>

          <pre
            bind:this={cvPreRef}
            class="max-h-[calc(100vh-315px)] overflow-y-auto rounded-lg border border-surface-0 bg-base p-3 font-mono text-[0.6875rem] leading-relaxed whitespace-pre-wrap text-subtext-1 select-text"
          >{#if !activeResume.raw_text}No text could be extracted from this resume.{:else}{#each cvHighlightResult.parts as part}{#if part.match}<mark
                  data-cv-match-active={part.matchIdx === activeMatchIdx ? "true" : undefined}
                  class={`rounded-xs px-0.5 ${
                    part.matchIdx === activeMatchIdx
                      ? "bg-peach font-bold text-on-accent"
                      : "bg-yellow/30 text-yellow"
                  }`}
                >{part.text}</mark>{:else}{part.text}{/if}{/each}{/if}</pre>
        </div>
      {/if}
    {:else}
      <!-- Submissions Tab -->
      {#if submissions.length === 0}
        <div class="rounded-lg border border-dashed border-surface-0 p-6 text-center text-xs text-overlay-0">
          Candidate has not been submitted to any job requisitions yet.
        </div>
      {:else}
        <div class="space-y-2.5">
          {#each submissions as sub (sub.application_id)}
            <div class="rounded-lg border border-surface-0 bg-base p-3 text-xs">
              <div class="flex items-start justify-between gap-2">
                <div>
                  <button
                    type="button"
                    onclick={() => void ats.openJobTab(sub.job_id, { focus: true })}
                    class="cursor-pointer text-left font-semibold text-rosewater hover:underline"
                  >
                    {sub.job_title}
                  </button>
                  <div>
                    <button
                      type="button"
                      onclick={() => void ats.openClientTab(sub.client_id, { focus: true })}
                      class="cursor-pointer text-left text-subtext-0 hover:text-blue hover:underline"
                    >
                      {sub.client_name}
                    </button>
                  </div>
                </div>
                <span class="rounded bg-surface-0 px-2 py-0.5 text-[0.625rem] font-semibold text-blue">
                  {sub.stage_name ?? sub.status}
                </span>
              </div>

              <!-- Interactive Rating & Status -->
              <div class="mt-2.5 flex flex-wrap items-center justify-between gap-2 border-t border-surface-0/70 pt-2">
                <div class="flex items-center gap-1" role="group" aria-label="Candidate rating">
                  {#each [1, 2, 3, 4, 5] as star}
                    {@const filled = (sub.rating ?? 0) >= star}
                    <button
                      type="button"
                      onclick={() =>
                        void ats.updateApplicationRating(
                          sub.application_id,
                          sub.rating === star ? null : star
                        )
                      }
                      class="cursor-pointer p-0.5 transition"
                      title={`Rate ${star} star${star === 1 ? "" : "s"}`}
                      aria-label={`Rate ${star} star${star === 1 ? "" : "s"}`}
                    >
                      <Star
                        class={`size-3.5 ${
                          filled
                            ? "fill-yellow text-yellow"
                            : "text-surface-2 hover:text-yellow/70"
                        }`}
                      />
                    </button>
                  {/each}
                </div>

                <select
                  value={sub.status}
                  onchange={(e) =>
                    void ats.updateApplicationStatus(
                      sub.application_id,
                      (e.currentTarget as HTMLSelectElement).value
                    )
                  }
                  class="cursor-pointer rounded border border-surface-1 bg-mantle px-1.5 py-0.5 text-[0.6875rem] font-medium text-text focus:border-blue focus:outline-none"
                >
                  <option value="active">Active</option>
                  <option value="hired">Hired</option>
                  <option value="rejected">Rejected</option>
                  <option value="withdrawn">Withdrawn</option>
                </select>
              </div>

              <div class="mt-2 flex items-center justify-between border-t border-surface-0 pt-2 text-[0.6875rem] text-overlay-0">
                <span>Applied {formatDate(sub.applied_at)}</span>
                <div class="flex items-center gap-3">
                  {#if confirmDeleteSubmissionId === sub.application_id}
                    <button
                      type="button"
                      onclick={() => {
                        confirmDeleteSubmissionId = null;
                        void ats.deleteSubmission(sub.application_id, profile.id, sub.job_id);
                      }}
                      class="cursor-pointer font-semibold text-red hover:underline"
                    >
                      Confirm Remove
                    </button>
                    <button
                      type="button"
                      onclick={() => (confirmDeleteSubmissionId = null)}
                      class="cursor-pointer text-subtext-0 hover:text-text"
                    >
                      Cancel
                    </button>
                  {:else}
                    <button
                      type="button"
                      onclick={() => (confirmDeleteSubmissionId = sub.application_id)}
                      class="cursor-pointer text-subtext-0 hover:text-red"
                    >
                      Remove
                    </button>
                  {/if}
                  <button
                    type="button"
                    onclick={() => void ats.jumpToBoard(sub.client_id, sub.job_id, profile.id)}
                    class="inline-flex cursor-pointer items-center gap-1 font-semibold text-green hover:underline"
                  >
                    <span>View on Board</span>
                    <ArrowRight class="size-3" />
                  </button>
                </div>
              </div>
            </div>
          {/each}
        </div>
      {/if}
    {/if}
  </div>
{/if}
