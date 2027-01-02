<!-- A small state word, such as Running or Blocked. -->
<script lang="ts">
    let { text, look = 'plain' }: { text: string; look?: 'plain' | 'good' | 'bad' | 'warn' | 'accent' } = $props();
    const LOOKS = {
        plain: 'bg-tint text-muted', good: 'bg-good/12 text-good', bad: 'bg-bad/12 text-bad', warn: 'bg-warn/14 text-warn',
        accent: 'bg-accent-soft text-accent-text',
    };
</script>

<span class={['inline-flex min-h-5.5 items-center rounded-full px-2.5 text-xs whitespace-nowrap', LOOKS[look]]}>{text}</span>
