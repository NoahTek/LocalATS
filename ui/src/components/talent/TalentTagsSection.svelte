<script lang="ts">
  import { Plus, X } from "@lucide/svelte";
  import type { CandidateProfile } from "../../lib/api";
  import { parseTags } from "../../lib/format";
  import { ats } from "../../lib/state.svelte";

  interface Props {
    profile: CandidateProfile;
  }

  let { profile }: Props = $props();

  let tagDraft = $state("");

  $effect(() => {
    void profile.id;
    tagDraft = "";
  });

  async function saveTagsList(nextTags: string[]) {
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
    if (!raw) return;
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
    const next = parseTags(profile.tags).filter((t) => t !== tagToRemove);
    await saveTagsList(next);
  }
</script>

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
