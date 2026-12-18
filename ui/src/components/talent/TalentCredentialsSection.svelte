<script lang="ts">
  interface Props {
    additionalLinks: string[];
    certifications: string[];
    languages: string[];
  }

  let { additionalLinks, certifications, languages }: Props = $props();

  function isSafeHttpUrl(url: string): boolean {
    try {
      const parsed = new URL(url.trim());
      return parsed.protocol === "http:" || parsed.protocol === "https:";
    } catch {
      return false;
    }
  }
</script>

{#if additionalLinks.length > 0 || certifications.length > 0 || languages.length > 0}
  <div class="rounded-lg border border-surface-0 bg-base p-3 text-xs space-y-2">
    {#if additionalLinks.length > 0}
      <div>
        <div class="mb-1 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
          Links
        </div>
        <div class="flex flex-col gap-1">
          {#each additionalLinks as url}
            {#if isSafeHttpUrl(url)}
              <a
                href={url.trim()}
                target="_blank"
                rel="noopener noreferrer"
                class="truncate text-blue hover:underline"
              >
                {url}
              </a>
            {:else}
              <span class="truncate text-subtext-1">{url}</span>
            {/if}
          {/each}
        </div>
      </div>
    {/if}
    {#if certifications.length > 0}
      <div>
        <div class="mb-1 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
          Certifications
        </div>
        <div class="flex flex-wrap gap-1">
          {#each certifications as cert}
            <span class="rounded bg-surface-0 px-1.5 py-0.5 text-[0.6875rem] text-subtext-1">
              {cert}
            </span>
          {/each}
        </div>
      </div>
    {/if}
    {#if languages.length > 0}
      <div>
        <div class="mb-1 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
          Languages
        </div>
        <div class="text-subtext-1">{languages.join(", ")}</div>
      </div>
    {/if}
  </div>
{/if}
