<!-- A progress bar. `value` runs from 0 to 1; `label` names it for screen readers. -->
<script lang="ts">
    let { value, label }: { value: number; label: string } = $props();
    const percent = $derived(Math.round(Math.min(1, Math.max(0, value || 0)) * 100));
</script>

<div role="progressbar" aria-label={label} aria-valuenow={percent} aria-valuemin="0" aria-valuemax="100" class="h-1.5 overflow-hidden rounded-full bg-track">
    <div class="h-full rounded-full bg-accent transition-[width] duration-400 ease-linear" style:width="{percent}%"></div>
</div>
