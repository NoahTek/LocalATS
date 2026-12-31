<script lang="ts">
  import { ExternalLink, Mail, Phone, Tag } from "@lucide/svelte";
  import type { CandidateProfile } from "../../lib/api";
  import { formatDate, isSafeHttpUrl } from "../../lib/format";

  interface Props {
    profile: CandidateProfile;
  }

  let { profile }: Props = $props();
</script>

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
      <dd class="truncate text-blue">
        {#if profile.linkedin_url && isSafeHttpUrl(profile.linkedin_url)}
          <a
            href={profile.linkedin_url}
            target="_blank"
            rel="noopener noreferrer"
            class="hover:underline"
          >
            {profile.linkedin_url}
          </a>
        {:else}
          {profile.linkedin_url ?? "—"}
        {/if}
      </dd>
    </div>
    <div class="flex items-center justify-between gap-2">
      <dt class="text-overlay-0">Location</dt>
      <dd class="truncate text-subtext-1">{profile.location ?? "—"}</dd>
    </div>
    <div class="flex items-center justify-between gap-2">
      <dt class="text-overlay-0">Experience</dt>
      <dd class="text-subtext-1">
        {profile.total_experience_years != null
          ? `${profile.total_experience_years} yrs`
          : "—"}
      </dd>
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
