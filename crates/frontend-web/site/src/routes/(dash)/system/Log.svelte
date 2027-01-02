<!-- The bot's log, for admins: warnings and errors tinted, scrolled to its end. `read` fetches it again. -->
<script lang="ts">
    import { onDestroy, onMount, tick } from 'svelte';
    import { get } from '#lib/api.ts';
    import { told } from '#lib/state.svelte.ts';
    import { Button, Card } from '#lib/ui/index.ts';

    let lines = $state(['Loading…']);
    let box = $state<HTMLElement>();
    let alive = true;
    onDestroy(() => { alive = false; });
    onMount(() => { read(); });

    async function read() {
        const reply = await get<string>('/panel/log');
        if (!alive) return;
        lines = told(reply) ? (reply.data || 'The log is empty.').replace(/\n$/, '').split('\n') : [reply.error ?? ''];
        await tick();
        if (box) box.scrollTop = box.scrollHeight;
    }

    const tint = (line: string) => /\bERROR\b/.test(line) ? 'bg-bad/10 text-bad' : /\bWARN\b/.test(line) ? 'bg-warn/8 text-warn' : '';
</script>

<Card class="grid-cols-[minmax(0,1fr)]">
    <div class="flex flex-wrap items-center justify-between gap-3">
        <h2>Log</h2>
        <Button small onclick={read}>Refresh</Button>
    </div>
    <pre bind:this={box} aria-label="Log" {@attach (node) => { node.tabIndex = 0; }} class="max-h-112 min-w-0 overflow-auto rounded-field border border-line bg-field py-3 font-sans text-[0.8125rem] leading-relaxed tabular-nums">{#each lines as line, i (i)}<span class={['block px-4 whitespace-pre-wrap wrap-anywhere', tint(line)]}>{line + '\n'}</span>{/each}</pre>
</Card>
