<!-- The light and dark switch at the top right of every page. -->
<script lang="ts">
    import { on } from 'svelte/events';
    import Moon from '@lucide/svelte/icons/moon';
    import Sun from '@lucide/svelte/icons/sun';

    let now = $state(window.rmlxTheme.now());
    const label = $derived(now === 'light' ? 'Use the dark theme' : 'Use the light theme');
    $effect(() => on(window, 'theme', () => { now = window.rmlxTheme.now(); }));
</script>

<button type="button" title={label} aria-label={label} onclick={(event) => window.rmlxTheme.flip(event)} class="grid size-10 shrink-0 place-items-center rounded-field border border-line-strong bg-card text-muted transition-colors hover:bg-hover hover:text-text">
    {#if now === 'light'}<Moon class="size-4.5" aria-hidden="true" />{:else}<Sun class="size-4.5" aria-hidden="true" />{/if}
</button>
