<!-- What an empty list says. -->
<script lang="ts">
    let { text }: { text: string } = $props();
</script>

<p class="rounded-card border border-dashed border-line-strong px-4 py-11 text-center text-muted wrap-anywhere">{text}</p>
