<!-- One task: its name and state, progress, numbers, Start now and Cancel, and the question it waits on. `label`: the
     state in plain words; `left`: seconds as time to go; `info`: the line of facts; `keep`: holds the keyboard's place
     in the row when the pressed button is gone; `choose`: opens the page that picks files. -->
<script lang="ts">
    import { onDestroy, tick } from 'svelte';
    import { post } from '#lib/api.ts';
    import { admin, say } from '#lib/state.svelte.ts';
    import { Badge, Bar, Button } from '#lib/ui/index.ts';
    import { size } from '#lib/words.ts';
    import { act, plain, type Prompt, type Row } from './live.svelte.ts';
    import Working from './Working.svelte';

    const LOOK: Record<string, [string, 'plain' | 'accent' | 'good' | 'bad']> = {
        QueuedDownload: ['Waiting', 'plain'], Downloading: ['Downloading', 'accent'], Processing: ['Processing', 'accent'],
        QueuedUpload: ['Waiting to send', 'plain'], Uploading: ['Sending', 'accent'], Seeding: ['Seeding', 'good'],
        Done: ['Done', 'good'], Failed: ['Failed', 'bad'], Cancelled: ['Cancelled', 'plain'],
    };
    const REASONS: Record<string, string> = {
        'registry.none_accepts': 'No tool here can handle it, or no cloud is set up',
        'ul_rclone.no_destination': 'No cloud is set up, choose This PC',
        'dl_rclone.no_config': 'No cloud is set up, choose This PC',
        'ul_tg.no_chat': 'No Telegram chat to send it to',
    };

    let { row, prompt }: { row: Row; prompt?: Prompt } = $props();
    let item = $state<HTMLElement>();
    let gone = false;
    onDestroy(() => { gone = true; });

    const task = $derived(row.task);
    const id = $derived(String(task.id));
    const name = $derived(task.name || 'Download ' + task.id);
    const [label, look] = $derived(LOOK[row.state] ?? [row.state, 'plain' as const]);
    const queued = $derived(row.state.startsWith('Queued'));
    const share = $derived(task.total ? Math.min(1, task.done / task.total) : null);
    const info = $derived.by(() => {
        const parts: string[] = [];
        if (row.error) parts.push(REASONS[row.error] ?? plain(row.error));
        if (!row.ended && task.total) parts.push(size(task.done) + ' of ' + size(task.total));
        else if (task.total || task.done) parts.push(size(task.total || task.done));
        if (!row.ended && task.speed) {
            parts.push(size(task.speed) + '/s');
            if (task.total > task.done) parts.push(left((task.total - task.done) / task.speed) + ' left');
        }
        return parts.join(' · ');
    });

    function left(seconds: number): string {
        const s = Math.ceil(seconds);
        if (s < 60) return s + 's';
        return s < 3600 ? Math.ceil(s / 60) + 'm' : Math.floor(s / 3600) + 'h ' + Math.floor((s % 3600) / 60) + 'm';
    }

    async function keep(run: () => Promise<unknown>) {
        await run();
        await tick();
        if (document.activeElement === document.body) item?.focus({ preventScroll: true });
    }

    async function choose(at: number) {
        const tab = window.open('', '_blank');
        const link = await post<{ url: string }>('/tasks/select', { id: String(at) });
        if (!link.ok) { tab?.close(); say(link.error); }
        else if (tab) tab.location.href = link.data.url;
        else if (!gone) location.href = link.data.url;
    }
</script>

<li bind:this={item} tabindex="-1" aria-label={name} class="grid gap-3 px-5 py-4 outline-none">
    <div class="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-6">
        <div class="grid gap-2 max-sm:col-span-2">
            <div class="flex items-start justify-between gap-4">
                <div class="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1">
                    <b class={['wrap-anywhere', row.ended && 'text-muted']}>{name}</b><Badge text={label} {look} />
                </div>
                {#if share !== null && !row.ended}<span class="font-semibold tabular-nums">{Math.floor(share * 100)}%</span>{/if}
            </div>
            {#if !row.ended}
                {#if share !== null || queued}<Bar value={share ?? 0} label="Progress" />{:else}<Working label="Progress" />{/if}
            {/if}
        </div>
        {#if info}<p class="col-start-1 row-start-2 mt-2 text-[0.8125rem] text-muted tabular-nums wrap-anywhere">{info}</p>{/if}
        {#if !row.ended}
            <div class="col-start-2 row-start-2 flex gap-2 max-sm:mt-3 sm:row-span-2 sm:row-start-1">
                {#if admin() && queued}<Button look="quiet" small onclick={() => keep(() => act('/tasks/force', { id }))}>Start now</Button>{/if}
                <Button look="quiet" small onclick={() => keep(() => act('/tasks/cancel', { id }))}>Cancel</Button>
            </div>
        {/if}
    </div>
    <div aria-live="polite" class="empty:hidden">
        {#if prompt && !row.ended}
            {const { id: at, text, options } = $derived(prompt)}
            <div class="flex flex-wrap items-center gap-x-4 gap-y-3 rounded-field bg-tint px-4 py-3">
                <p class="flex-[1_1_16rem] text-sm whitespace-pre-line wrap-anywhere">{plain(text)}</p>
                <div class="flex flex-wrap gap-2">
                    {#if options}
                        {#each options as option, index (index)}
                            <Button small onclick={() => keep(() => act('/tasks/answer', { id: String(at), option: String(index) }))}>{option}</Button>
                        {/each}
                    {:else}
                        <Button small onclick={() => choose(at)}>Choose files</Button>
                    {/if}
                </div>
            </div>
        {/if}
    </div>
</li>
