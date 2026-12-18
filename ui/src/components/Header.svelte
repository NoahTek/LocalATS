<script lang="ts">
  import { BriefcaseBusiness, Building2, PanelLeftOpen, PanelRightOpen, Search, UserRound, X } from "@lucide/svelte";
  import { onMount } from "svelte";
  import { api, type CandidateProfile, type Client, type Job } from "../lib/api";
  import { ats } from "../lib/state.svelte";

  type QuickJumpItem =
    | { kind: "candidate"; id: number; label: string; sub: string }
    | { kind: "job"; id: number; label: string; sub: string }
    | { kind: "client"; id: number; label: string; sub: string };

  let quickQuery = $state("");
  let isOpen = $state(false);
  let activeIndex = $state(0);
  let candidateResults = $state<CandidateProfile[]>([]);
  let allJobs = $state<Job[]>([]);
  let jobsLoaded = $state(false);
  let loadingCandidates = $state(false);
  let inputEl: HTMLInputElement | null = null;
  let containerEl: HTMLDivElement | null = null;
  let searchTimer: ReturnType<typeof setTimeout> | null = null;
  let requestSeq = 0;

  async function ensureJobsLoaded() {
    if (jobsLoaded) return;
    try {
      allJobs = await api.listJobs(null);
      jobsLoaded = true;
    } catch {
      // Fall back to currently loaded client jobs if global fetch fails
      allJobs = ats.jobs;
    }
  }

  function handleInput(value: string) {
    quickQuery = value;
    activeIndex = 0;
    const trimmed = value.trim();
    if (!trimmed) {
      if (searchTimer) clearTimeout(searchTimer);
      candidateResults = [];
      loadingCandidates = false;
      isOpen = false;
      return;
    }

    isOpen = true;
    void ensureJobsLoaded();

    if (searchTimer) clearTimeout(searchTimer);
    const seq = ++requestSeq;
    loadingCandidates = true;
    searchTimer = setTimeout(async () => {
      try {
        const res = await api.queryTalentPool(trimmed, null, 6);
        if (seq === requestSeq) {
          candidateResults = res;
        }
      } finally {
        if (seq === requestSeq) {
          loadingCandidates = false;
        }
      }
    }, 150);
  }

  const matchedJobs = $derived.by(() => {
    const q = quickQuery.trim().toLowerCase();
    if (!q) return [] as Job[];
    const source = jobsLoaded ? allJobs : ats.jobs;
    return source
      .filter(
        (j) =>
          j.title.toLowerCase().includes(q) ||
          (j.location && j.location.toLowerCase().includes(q)) ||
          j.status.toLowerCase().includes(q)
      )
      .slice(0, 5);
  });

  const matchedClients = $derived.by(() => {
    const q = quickQuery.trim().toLowerCase();
    if (!q) return [] as Client[];
    return ats.clients
      .filter(
        (c) =>
          c.name.toLowerCase().includes(q) ||
          (c.contact_email && c.contact_email.toLowerCase().includes(q)) ||
          (c.contact_name && c.contact_name.toLowerCase().includes(q))
      )
      .slice(0, 5);
  });

  const clientNameById = $derived(
    new Map(ats.clients.map((c) => [c.id, c.name]))
  );

  const flatItems = $derived.by((): QuickJumpItem[] => {
    const items: QuickJumpItem[] = [];
    for (const c of candidateResults) {
      const name = `${c.first_name} ${c.last_name}`.trim() || c.email || `Candidate #${c.id}`;
      const sub = [c.current_title, c.current_company].filter(Boolean).join(" @ ") || c.email || "";
      items.push({ kind: "candidate", id: c.id, label: name, sub });
    }
    for (const j of matchedJobs) {
      const clientName = clientNameById.get(j.client_id) ?? "";
      const sub = [clientName, j.location, j.status].filter(Boolean).join(" • ");
      items.push({ kind: "job", id: j.id, label: j.title, sub });
    }
    for (const cl of matchedClients) {
      const sub = [cl.contact_name, cl.contact_email, cl.status].filter(Boolean).join(" • ");
      items.push({ kind: "client", id: cl.id, label: cl.name, sub });
    }
    return items;
  });

  function selectItem(item: QuickJumpItem) {
    isOpen = false;
    quickQuery = "";
    candidateResults = [];
    inputEl?.blur();
    if (item.kind === "candidate") {
      void ats.openCandidateTab(item.id, { focus: true });
    } else if (item.kind === "job") {
      void ats.openJobTab(item.id, { focus: true });
    } else {
      void ats.openClientTab(item.id, { focus: true });
    }
  }

  function clearQuickJump() {
    if (searchTimer) clearTimeout(searchTimer);
    quickQuery = "";
    candidateResults = [];
    loadingCandidates = false;
    isOpen = false;
  }

  function handleKeydown(e: KeyboardEvent) {
    if (!isOpen && (e.key === "ArrowDown" || e.key === "Enter") && quickQuery.trim()) {
      isOpen = true;
      return;
    }
    if (!isOpen) return;

    if (e.key === "Escape") {
      e.preventDefault();
      isOpen = false;
      inputEl?.blur();
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      if (flatItems.length > 0) {
        activeIndex = (activeIndex + 1) % flatItems.length;
      }
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      if (flatItems.length > 0) {
        activeIndex = (activeIndex - 1 + flatItems.length) % flatItems.length;
      }
    } else if (e.key === "Enter" && flatItems.length > 0) {
      e.preventDefault();
      const target = flatItems[activeIndex] ?? flatItems[0];
      if (target) selectItem(target);
    }
  }

  onMount(() => {
    const onGlobalKeydown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        inputEl?.focus();
        inputEl?.select();
        void ensureJobsLoaded();
        if (quickQuery.trim()) isOpen = true;
      }
    };
    const onPointerDown = (e: PointerEvent) => {
      if (containerEl && !containerEl.contains(e.target as Node)) {
        isOpen = false;
      }
    };
    window.addEventListener("keydown", onGlobalKeydown);
    window.addEventListener("pointerdown", onPointerDown);
    return () => {
      if (searchTimer) clearTimeout(searchTimer);
      window.removeEventListener("keydown", onGlobalKeydown);
      window.removeEventListener("pointerdown", onPointerDown);
    };
  });
</script>

<header class="flex items-center justify-between gap-2 border-b border-surface-0 bg-mantle px-3 py-2 sm:gap-4 sm:px-3.5">
  <!-- Brand & Mobile Sidebar Toggle -->
  <div class="flex shrink-0 items-center gap-1.5">
    <button
      type="button"
      onclick={() => ats.toggleSidebar()}
      class="cursor-pointer rounded p-1 text-subtext-0 transition hover:bg-surface-0 hover:text-blue sm:hidden"
      title="Toggle navigation"
      aria-label="Toggle navigation"
    >
      <PanelLeftOpen class="size-4" />
    </button>
    <span class="flex items-center text-blue" aria-hidden="true">
      <svg viewBox="70 70 884 884" fill="currentColor" class="size-6 shrink-0">
        <path d="m 683.20508,80.748047 c -11.99896,6.16054 -5.83408,21.672763 -14.58015,31.722653 -6.68657,22.58621 -31.82619,27.54125 -50.86516,34.03521 -26.22932,8.86134 22.96417,18.0903 29.98411,21.72572 12.00856,4.62655 16.21402,15.17312 23.22487,23.36993 -2.64896,22.45019 19.90534,54.74425 21.38359,17.39844 5.07256,-9.98688 4.22212,-20.08283 12.85864,-27.5 13.0367,-19.53766 34.55358,-14.88076 52.85543,-25.39453 C 757.52406,140.06974 730.25574,142.80107 719,137 706.90554,124.12093 696.3969,113.04555 693.01948,92.949219 c -6.44585,-5.436437 2.24551,-14.748682 -9.8144,-12.201172 z m 129.58594,31.960933 c -12.14584,3.90426 -4.50623,25.05043 -19.6875,27.82813 -16.94709,-2.77597 -20.62073,19.16811 -2.85352,20.04883 18.89223,1.49458 13.49397,43.74708 30.74973,23.70937 C 825.07225,172.25747 834.1759,159.60296 848,157 c 17.25341,-11.26524 -34.79046,-21.17703 -27.55644,-43.52734 -2.14006,-1.37887 -5.26198,-0.38001 -7.65254,-0.76368 z M 465.75977,166.58984 C 432.3857,166.91756 397.46738,173.25005 368.8784,183.7042 349.49578,187.46769 332.88458,197.46306 314,205 c -13.20116,9.12513 -30.25215,20.81675 -43.31055,31.56055 -9.01215,8.44087 -22.6868,23.39155 -32.04179,31.43945 -9.1055,8.97729 -17.43819,20.19468 -24.7668,30.88086 -7.98968,9.52256 -12.8054,30.98045 -21.88084,38.11914 -8.94027,23.89095 -17.82157,50.44663 -24.33205,79.91406 0.98525,34.53097 -5.01551,74.30039 3.6139,105.65647 2.52357,13.34874 3.46803,27.18266 10.53037,40.49002 4.41082,17.76053 10.01981,34.61591 24.53989,42.93955 10.06378,2.85738 19.44501,11.22179 34.95272,12.95719 23.05796,4.97763 54.08956,6.44258 75.69515,-1.95729 14.89422,-3.90826 55.31993,-5.39299 41.53905,-29.75004 -7.56143,-7.11878 -14.77657,-14.43694 -22.89843,-21.53316 -9.76991,-8.29832 -9.66411,-18.50785 -18.00881,-26.46408 -3.95119,-14.24227 -11.62483,-28.86428 -14.38179,-42.87186 -3.06491,-20.66664 -11.83878,-48.95837 -0.13088,-66.43164 0.55419,-24.03632 14.62245,-42.8011 23.88086,-62.65391 6.22182,-6.40908 13.16136,-21.92815 21.35229,-27.29531 7.93614,-11.7127 23.45661,-17.98526 37.64766,-25 22.71316,-13.12642 50.76683,-19.97738 79.28911,-18.51965 19.11248,-0.71004 37.1663,5.61846 53.27149,10.13888 10.27396,5.77832 22.72178,8.99899 32.68945,16.44145 12.33008,18.68364 31.39841,-6.81731 44.75,-8.06068 10.51332,-11.15296 31.03912,-16.18827 44.30485,-25.95727 9.97653,-13.35651 40.49489,-10.51316 33.2557,-30.85328 -8.57626,-8.05652 -16.9051,-17.24977 -25.8711,-23.6289 C 636.31514,226.60104 626.18199,219.1076 615,210 c -15.98819,-6.83273 -28.9563,-14.25843 -44.71285,-20.1875 -9.58995,-6.52811 -26.88302,-7.01205 -38.53715,-13.97461 -21.74618,-4.45226 -43.5559,-7.48121 -65.99023,-9.24805 z m 418.15039,27.32032 c -1.33469,15.88804 -42.32358,21.11602 -19.58146,34.42247 13.44485,11.92778 22.73816,30.15931 33.12638,3.81381 21.91624,-4.21215 14.16642,-21.40276 -4.82422,-25.26558 -8.18482,-1.01001 1.75971,-13.57709 -8.7207,-12.9707 z m -72.87305,29.31445 c -12.74021,1.62377 -9.87219,18.95147 -14.97652,27.96489 -7.53376,15.67813 -25.0002,18.04016 -41.64453,22.43164 0.30854,19.37495 29.41948,11.7914 36.64453,27.06837 6.9468,4.8189 9.86148,47.89994 25.41011,32.84955 C 820.44164,314.5231 825.50515,293.19057 848,287 c 28.20837,-0.10926 9.7125,-21.13426 -9.34579,-21.24609 -21.23591,-6.04266 -15.28412,-31.75021 -27.6171,-42.5293 z M 722.625,261.98242 C 706.08202,266.77742 688.72885,276.83643 677,287 c -17.56714,4.49396 -31.09006,18.99814 -48,25 -13.49568,10.8057 -28.88425,18.23196 -44.61914,28.18945 C 572.66465,348.25468 554.36708,352.26224 543,364 c -32.58529,6.69486 -7.53418,24.20574 12.40622,28.16406 C 574.96736,395.21073 592.83157,402.22849 575,420 c -4.26276,10.43652 -17.52613,21.29 -20,36 -9.67425,10.71152 -16.60961,19.71824 -24,34 -10.56387,7.48522 -17.17695,18.89406 -27,28 -13.00217,18.84869 -28.25387,30.2039 -44.86914,43.13086 C 451.21407,569.22487 438.56902,575.44964 426,583 c -9.53768,7.81997 -21.65141,17.7889 -34,19 -5.08218,11.73134 -27.41811,7.10893 -35,19 -20.02694,3.5426 -39.66352,13.37889 -61.19922,14.42001 -24.26147,-0.48465 -49.89361,2.00555 -70.51172,-4.94931 C 212.60109,622.33138 198.73751,620.82443 190,612 c -6.61864,-5.66934 -14.96435,-10.97021 -19.93945,-17.93945 -12.55725,-10.39671 -17.06032,-29.72806 -21.86133,-42.25977 -4.35122,-22.32437 -9.00805,-47.46402 0.021,-67.41016 C 144.09941,453.79214 123.77973,495.47032 125,505 c -12.44112,9.12814 -7.62499,34.59581 -13.26978,50.4082 0.42557,20.02191 2.35801,40.84285 11.147,58.39583 4.27033,15.07861 12.62433,25.72898 21.33958,36.278 7.38566,10.1386 17.93128,22.64436 30.41406,28.60745 4.74524,4.72336 13.73054,10.09303 19.36913,14.31061 15.25254,2.03804 24.08388,13.82863 41.13086,15.06051 15.57963,5.70439 36.15928,10.64825 56.16899,9.3472 27.95132,1.13578 53.74958,-0.78478 79.00501,-7.36507 C 391.73754,706.41713 412.64021,698.2274 433,693 c 13.86371,-6.15621 27.37769,-14.87492 41.05703,-19 9.66489,-6.74131 22.15124,-14.05979 35.94297,-20 4.36449,-7.90837 16.9256,-8.2789 21.00029,-18.00006 C 542.92297,632.5653 548.36376,621.73603 556.35234,616 566.905,608.90107 577.43465,602.54748 583,592 c 9.34007,-5.49186 13.93995,-13.60909 22.63086,-21.31055 10.18351,-16.30442 23.17261,-28.56693 36.72164,-45.41195 5.60707,-9.55906 12.80767,-19.18621 17.51511,-26.43403 8.30413,-10.24252 11.00299,-19.71843 18.49571,-32.45485 C 688.32215,456.32474 707.54105,477.73406 717,485 c 17.58132,12.36382 34.39724,12.63725 27.22909,-17.625 3.10498,-31.61859 -4.48624,-61.33798 -4.92874,-92.42575 C 735.8498,337.19902 730.54599,299.67832 728,262 l -5.375,-0.0176 z M 694.36914,485.53906 C 671.84579,491.31514 670.11731,518.40441 654,532 c -10.45154,17.03967 -21.64609,29.43898 -35.68945,46.31055 -16.70353,17.841 -33.38749,36.63499 -52.42966,49.74997 C 558.48619,636.13923 551.04652,642.40217 542,646 531.09255,657.20043 515.51239,664.97325 503.58789,673.68945 487.30254,683.11404 471.12313,689.70888 454.18945,698.5 433.73593,704.39407 417.80411,716.32809 395,718 c -14.4676,7.722 -32.028,8.72453 -49,10 -15.81045,14.17398 -80.15436,-8.97653 -61,18.9999 1.36507,12.99974 18.03104,17.78203 19,31.05713 10.5481,8.51073 14.62364,17.79093 22,27.07383 13.93219,13.29789 22.69479,31.31457 40,44.86914 6.11659,13.86247 19.38551,23.79126 30,32 7.37427,11.98784 21.30434,21.57939 30.12314,36.54824 14.58994,11.92816 23.98484,26.14265 42.69345,24.74099 C 480.71441,933.23712 496.3714,921.24101 506,906 c 17.45308,-11.24215 31.58301,-28.82557 42.34375,-44.94531 9.1491,-9.01998 20.7099,-16.00822 24.78711,-29.17383 6.78896,-8.65173 20.1202,-15.54945 23.5625,-27.88086 7.42829,-7.43939 15.62445,-19.57451 22.1875,-28.25 10.00765,-10.38724 13.63898,-19.42243 21.94141,-30.89062 11.51443,-9.30073 13.98201,-25.72357 25.42964,-35.35938 7.89924,-12.11948 12.66901,-26.55607 23.36142,-36.42267 0.20596,-11.12981 9.6424,-18.98209 12.6933,-28.53868 6.92766,-8.15449 8.53936,-23.0498 16.3067,-29.46132 2.43717,-16.03602 13.77761,-30.73801 17.81831,-48.45038 C 743.30188,553.2821 744.32428,533.4571 748,518 c -8.0988,-6.76189 -18.13255,-11.88956 -28.05708,-13.00003 -5.78741,-7.47426 -17.57384,-13.00475 -25.57378,-19.46091 z" />
      </svg>
    </span>
    <span class="hidden text-sm font-bold text-text sm:inline">LocalATS</span>
  </div>

  <!-- Global Quick-Jump -->
  <div bind:this={containerEl} class="relative flex min-w-0 flex-1 max-w-md items-center">
    <Search class="pointer-events-none absolute left-2.5 size-3.5 text-overlay-0" />
    <input
      bind:this={inputEl}
      type="text"
      value={quickQuery}
      placeholder="Quick jump to candidates, jobs, clients... (Ctrl+K)"
      onfocus={() => {
        void ensureJobsLoaded();
        if (quickQuery.trim()) isOpen = true;
      }}
      oninput={(e) => handleInput((e.currentTarget as HTMLInputElement).value)}
      onkeydown={handleKeydown}
      class="w-full rounded-md border border-surface-1 bg-base py-1 pr-7 pl-8 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
    />
    {#if quickQuery.trim().length > 0}
      <button
        type="button"
        onclick={clearQuickJump}
        class="absolute right-2 cursor-pointer text-overlay-0 hover:text-text"
        aria-label="Clear quick jump"
      >
        <X class="size-3.5" />
      </button>
    {/if}

    {#if isOpen && quickQuery.trim().length > 0}
      <div class="absolute top-full right-0 left-0 z-50 mt-1.5 max-h-96 overflow-y-auto rounded-lg border border-surface-1 bg-mantle p-1.5 shadow-xl">
        {#if flatItems.length === 0}
          <div class="px-3 py-4 text-center text-xs text-overlay-0">
            {loadingCandidates ? "Searching..." : "No matching candidates, jobs, or clients."}
          </div>
        {:else}
          {@const candidateOffset = 0}
          {@const jobOffset = candidateResults.length}
          {@const clientOffset = candidateResults.length + matchedJobs.length}

          {#if candidateResults.length > 0}
            <div class="px-2 py-1 text-[0.625rem] font-semibold tracking-wider text-overlay-0 uppercase">
              Candidates
            </div>
            {#each candidateResults as c, idx (c.id)}
              {@const item = flatItems[candidateOffset + idx]}
              {@const active = activeIndex === candidateOffset + idx}
              <button
                type="button"
                onclick={() => selectItem(item)}
                onmouseenter={() => (activeIndex = candidateOffset + idx)}
                class={`flex w-full cursor-pointer items-center gap-2.5 rounded-md px-2.5 py-1.5 text-left text-xs transition ${
                  active ? "bg-surface-0 text-text" : "text-subtext-1 hover:bg-surface-0/60"
                }`}
              >
                <UserRound class="size-3.5 shrink-0 text-blue" />
                <div class="min-w-0 flex-1">
                  <div class="truncate font-medium text-text">{item.label}</div>
                  {#if item.sub}
                    <div class="truncate text-[0.6875rem] text-overlay-0">{item.sub}</div>
                  {/if}
                </div>
              </button>
            {/each}
          {/if}

          {#if matchedJobs.length > 0}
            <div class="mt-1 px-2 py-1 text-[0.625rem] font-semibold tracking-wider text-overlay-0 uppercase">
              Jobs
            </div>
            {#each matchedJobs as j, idx (j.id)}
              {@const item = flatItems[jobOffset + idx]}
              {@const active = activeIndex === jobOffset + idx}
              <button
                type="button"
                onclick={() => selectItem(item)}
                onmouseenter={() => (activeIndex = jobOffset + idx)}
                class={`flex w-full cursor-pointer items-center gap-2.5 rounded-md px-2.5 py-1.5 text-left text-xs transition ${
                  active ? "bg-surface-0 text-text" : "text-subtext-1 hover:bg-surface-0/60"
                }`}
              >
                <BriefcaseBusiness class="size-3.5 shrink-0 text-green" />
                <div class="min-w-0 flex-1">
                  <div class="truncate font-medium text-text">{item.label}</div>
                  {#if item.sub}
                    <div class="truncate text-[0.6875rem] text-overlay-0">{item.sub}</div>
                  {/if}
                </div>
              </button>
            {/each}
          {/if}

          {#if matchedClients.length > 0}
            <div class="mt-1 px-2 py-1 text-[0.625rem] font-semibold tracking-wider text-overlay-0 uppercase">
              Clients
            </div>
            {#each matchedClients as cl, idx (cl.id)}
              {@const item = flatItems[clientOffset + idx]}
              {@const active = activeIndex === clientOffset + idx}
              <button
                type="button"
                onclick={() => selectItem(item)}
                onmouseenter={() => (activeIndex = clientOffset + idx)}
                class={`flex w-full cursor-pointer items-center gap-2.5 rounded-md px-2.5 py-1.5 text-left text-xs transition ${
                  active ? "bg-surface-0 text-text" : "text-subtext-1 hover:bg-surface-0/60"
                }`}
              >
                <Building2 class="size-3.5 shrink-0 text-mauve" />
                <div class="min-w-0 flex-1">
                  <div class="truncate font-medium text-text">{item.label}</div>
                  {#if item.sub}
                    <div class="truncate text-[0.6875rem] text-overlay-0">{item.sub}</div>
                  {/if}
                </div>
              </button>
            {/each}
          {/if}
        {/if}
      </div>
    {/if}
  </div>

  <!-- Mobile Inspector Toggle -->
  <button
    type="button"
    onclick={() => ats.toggleInspector()}
    class="shrink-0 cursor-pointer rounded p-1 text-subtext-0 transition hover:bg-surface-0 hover:text-blue sm:hidden"
    title="Toggle inspector"
    aria-label="Toggle inspector"
  >
    <PanelRightOpen class="size-4" />
  </button>
</header>
