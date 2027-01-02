<!-- A bordered list, one `Row` per thing. -->
<script lang="ts">
    import type { Snippet } from 'svelte';
    let { children }: { children: Snippet } = $props();
</script>

<ul class="divide-y divide-line overflow-hidden rounded-card border border-line bg-card">{@render children()}</ul>
