<script lang="ts">
  import { onMount } from "svelte";
  import { KeyRound, X } from "@lucide/svelte";
  import { registerAuthTokenPrompt } from "../lib/api/client";
  import Modal from "./Modal.svelte";

  let open = $state(false);
  let token = $state("");
  let inputEl = $state<HTMLInputElement | null>(null);
  let pendingResolve: ((value: string | null) => void) | null = null;

  function settle(value: string | null) {
    const resolve = pendingResolve;
    pendingResolve = null;
    open = false;
    token = "";
    resolve?.(value);
  }

  function submit(e: SubmitEvent) {
    e.preventDefault();
    const trimmed = token.trim();
    settle(trimmed ? trimmed : null);
  }

  function cancel() {
    settle(null);
  }

  $effect(() => {
    if (open && inputEl) {
      inputEl.focus();
    }
  });

  onMount(() => {
    registerAuthTokenPrompt(() => {
      if (pendingResolve) {
        pendingResolve(null);
        pendingResolve = null;
      }
      token = "";
      open = true;
      const { promise, resolve } = Promise.withResolvers<string | null>();
      pendingResolve = resolve;
      return promise;
    });

    return () => {
      registerAuthTokenPrompt(null);
      if (pendingResolve) {
        pendingResolve(null);
        pendingResolve = null;
      }
    };
  });
</script>

{#if open}
  <Modal onClose={cancel} ariaLabelledBy="auth-token-modal-title" class="max-w-md" zClass="z-[70]">
    <form onsubmit={submit}>
      <div class="flex items-center justify-between border-b border-surface-0 bg-base px-5 py-3.5">
        <h2 id="auth-token-modal-title" class="inline-flex items-center gap-2 text-sm font-bold text-text">
          <KeyRound class="size-4 text-blue" />
          <span>Access Token Required</span>
        </h2>
        <button
          type="button"
          onclick={cancel}
          class="cursor-pointer rounded p-1 text-overlay-0 hover:text-text"
          aria-label="Close"
        >
          <X class="size-4" />
        </button>
      </div>

      <div class="space-y-3 p-5 text-xs">
        <p class="text-subtext-0">
          This LocalATS server requires an access token (<code class="rounded bg-surface-0 px-1 py-0.5 font-mono text-[0.6875rem] text-text">LOCALATS_TOKEN</code>). It will be stored only for this browser session.
        </p>

        <label class="block">
          <span class="mb-1 block font-medium text-text">Bearer Token</span>
          <input
            bind:this={inputEl}
            type="password"
            bind:value={token}
            autocomplete="off"
            spellcheck="false"
            placeholder="Enter access token"
            class="w-full rounded-md border border-surface-1 bg-base px-3 py-2 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </label>
      </div>

      <div class="flex items-center justify-end gap-2 border-t border-surface-0 bg-base px-5 py-3">
        <button
          type="button"
          onclick={cancel}
          class="cursor-pointer rounded-md border border-surface-1 bg-surface-0 px-3 py-1.5 text-xs font-medium text-text transition hover:bg-surface-1"
        >
          Cancel
        </button>
        <button
          type="submit"
          class="cursor-pointer rounded-md bg-blue px-3 py-1.5 text-xs font-semibold text-on-accent transition hover:brightness-110"
        >
          Continue
        </button>
      </div>
    </form>
  </Modal>
{/if}
