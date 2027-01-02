<!-- A thin bar that slides while something runs without a known end. `label` names it for screen readers. -->
<script lang="ts">
    let { label }: { label: string } = $props();
</script>

<div role="progressbar" aria-label={label} class="h-1.5 overflow-hidden rounded-full bg-track"><div class="slide h-full w-1/4 rounded-full bg-accent"></div></div>

<style>
    .slide { animation: slide 1.8s ease-in-out infinite alternate; }
    @keyframes slide { to { translate: 300% 0; } }
</style>
