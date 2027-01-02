<!-- RSS feeds: the scheduler bar, a page of five feeds, paging, and the add and edit dialogs. `load` fetches a page,
     `again` reloads it after a change, `change` pauses, resumes or removes a feed. -->
<script lang="ts">
    import { onDestroy, onMount, tick } from 'svelte';
    import { call, get } from '#lib/api.ts';
    import { say, sure, told } from '#lib/state.svelte.ts';
    import { Badge, Button, None, Rows } from '#lib/ui/index.ts';
    import Feed from './Feed.svelte';
    import Forms from './Forms.svelte';
    import type { Feed as One, Listing } from './types.ts';

    let listing = $state<Listing | null>(null);
    let all = $state(false);
    let from = $state(0);
    let box = $state<HTMLElement>();
    let forms = $state<Forms>();
    let turn = 0;
    let alive = true;
    onDestroy(() => { alive = false; });
    onMount(() => { load(false, 0); });

    async function load(nextAll: boolean, nextFrom: number) {
        const own = ++turn;
        const reply = await get<Listing>('/panel/feeds?' + new URLSearchParams({ all: String(nextAll), start: String(nextFrom) }));
        if (!alive || own !== turn || !told(reply)) return;
        const focused = box?.contains(document.activeElement);
        all = nextAll;
        from = nextFrom;
        listing = reply.data;
        await tick();
        if (focused && !box?.contains(document.activeElement)) box?.focus();
    }

    async function turnTo(next: number) {
        await load(all, next);
        if (alive) box?.focus();
    }

    async function again(text?: string) {
        await load(all, from && listing?.feeds.length === 1 ? Math.max(0, from - 5) : from);
        if (text && alive) say(text, true);
    }

    async function change(feed: One, action: 'pause' | 'resume' | 'remove', text: string) {
        if (action === 'remove' && !await sure('Remove the feed ' + feed.title + '?', 'Remove feed')) return;
        if (!alive) return;
        const done = await call('POST', '/panel/feeds/change', { title: feed.title, action });
        if (!alive || !told(done)) return;
        await again(feed.title + text);
        if (action === 'remove') box?.focus();
    }

    async function scheduler(on: boolean) {
        const done = await call('POST', '/panel/feeds/scheduler', { on });
        if (alive && told(done)) await again();
    }
</script>

{#if listing}
    {const { feeds, total, scheduler: checking } = $derived(listing)}
    <div class="mb-4 flex flex-wrap items-center justify-between gap-3">
        {#if checking}
            <div class="flex flex-wrap items-center gap-2">
                <Badge text={checking.running ? 'Checking feeds' : 'Stopped'} look={checking.running ? 'good' : 'warn'} />
                <Button small look="quiet" onclick={() => scheduler(!checking.running)}>{checking.running ? 'Stop checking' : 'Start checking'}</Button>
                <Button small look="quiet" onclick={() => load(!all, 0)}>{all ? 'Show mine' : 'Show everyone’s'}</Button>
            </div>
        {/if}
        <Button look="main" class="ml-auto" onclick={() => forms?.add()}>Add a feed</Button>
    </div>
    {#if checking && !checking.chat}
        <p class="mb-4 text-[0.8125rem] text-muted">New items are posted to RSS_CHAT in Telegram. It isn’t set, so nothing is posted yet.</p>
    {/if}
    <div bind:this={box} tabindex="-1" class="outline-none">
        {#if feeds.length}
            <Rows>
                {#each feeds as feed, i (i + ':' + feed.title)}
                    <Feed {feed} {change} edit={() => forms?.edit(feed)} />
                {/each}
            </Rows>
        {:else}
            <None text="No feeds yet." />
        {/if}
    </div>
    <div class="mt-4 flex justify-end gap-2">
        {#if from > 0}<Button onclick={() => turnTo(Math.max(0, from - 5))}>Back</Button>{/if}
        {#if from + 5 < total}<Button onclick={() => turnTo(from + 5)}>Next</Button>{/if}
    </div>
{/if}
<Forms bind:this={forms} {again} />
