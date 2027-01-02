<!-- A bordered box for one subject, with an optional `title`. -->
<script lang="ts">
    import type { Snippet } from 'svelte';
    let { title, class: extra = '', children }: { title?: string; class?: string; children: Snippet } = $props();
</script>

<section class={['grid gap-4 rounded-card border border-line bg-card p-5', extra]}>
    {#if title}<h2>{title}</h2>{/if}
    {@render children()}
</section>
