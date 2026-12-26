<script lang="ts">
  import { ats } from "../lib/state.svelte";
  import SettingsAboutSection from "./settings/SettingsAboutSection.svelte";
  import SettingsAppearanceSection from "./settings/SettingsAppearanceSection.svelte";
  import SettingsManageListSection from "./settings/SettingsManageListSection.svelte";
  import SettingsOcrSection from "./settings/SettingsOcrSection.svelte";
  import SettingsSyncSection from "./settings/SettingsSyncSection.svelte";

  const sourceItems = $derived(
    ats.sources.map((s) => ({
      id: s.id,
      label: s.label,
      badge: s.key,
      monoBadge: true,
      locked: s.key === "direct",
      searchText: s.key,
    }))
  );

  const tagItems = $derived(
    ats.tags.map((t) => ({
      id: t.id,
      label: t.name,
      badge: String(t.candidate_count),
    }))
  );
</script>

<div class="flex flex-1 flex-col overflow-y-auto bg-base p-6">
  <div class="mx-auto flex w-full max-w-2xl flex-col gap-6">
    <div>
      <h1 class="text-base font-bold text-text">Settings</h1>
      <p class="mt-0.5 text-xs text-subtext-0">
        Customize workspace appearance and local resume parsing options.
      </p>
    </div>

    <SettingsAppearanceSection />

    <SettingsOcrSection />

    <SettingsSyncSection />

    <SettingsManageListSection
      title="Candidate Sources"
      description="Manage sourcing channels used when adding, ingesting, or filtering candidates."
      searchPlaceholder="Filter sources..."
      addPlaceholder="New source name..."
      addButtonLabel="Add Source"
      renameTitle="Rename source"
      deleteTitle="Delete source"
      items={sourceItems}
      onAdd={async (label) => Boolean(await ats.createSource(label))}
      onRename={async (id, label) => Boolean(await ats.updateSource(id, label))}
      onDelete={(id) => ats.deleteSource(id)}
    />

    <SettingsManageListSection
      title="Skills & Tags"
      description="Rename or delete tags globally across all candidates."
      countLabel={`${ats.tags.length} tags`}
      searchPlaceholder="Filter tags..."
      addPlaceholder="New tag name..."
      addButtonLabel="Add Tag"
      renameTitle="Rename tag"
      deleteTitle="Delete tag"
      items={tagItems}
      onAdd={async (name) => Boolean(await ats.createTag(name))}
      onRename={async (id, name) => Boolean(await ats.updateTag(id, name))}
      onDelete={(id) => ats.deleteTag(id)}
    />

    <SettingsAboutSection />
  </div>
</div>
