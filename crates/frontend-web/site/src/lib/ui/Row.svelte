<!-- One line of `Rows`: a name with its state beside it (`state`), a quieter line of facts, and the buttons at the end. -->
<script lang="ts">
    import type { Snippet } from 'svelte';
    let { name, info = '', state, children }: { name: string; info?: string; state?: Snippet; children?: Snippet } = $props();
</script>

<li class="flex flex-wrap items-center justify-between gap-x-5 gap-y-3 px-5 py-3.5">
    <div class="min-w-0 flex-[1_1_16rem]">
        <div class="flex flex-wrap items-center gap-x-3 gap-y-1"><b class="wrap-anywhere">{name}</b>{@render state?.()}</div>
        {#if info}<p class="text-[0.8125rem] text-muted wrap-anywhere">{info}</p>{/if}
    </div>
    {#if children}<div class="flex flex-wrap items-center gap-2">{@render children()}</div>{/if}
</li>
