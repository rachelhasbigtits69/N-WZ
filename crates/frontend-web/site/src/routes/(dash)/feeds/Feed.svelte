<!-- One feed: its state and last item, Items, Pause or Resume, More for Edit and Remove, and its items when opened. -->
<script lang="ts">
    import { onDestroy } from 'svelte';
    import { call } from '#lib/api.ts';
    import { start, told } from '#lib/state.svelte.ts';
    import { Badge, Button, Menu, Row } from '#lib/ui/index.ts';
    import { size } from '#lib/words.ts';
    import type { Feed, Item } from './types.ts';

    interface Props {
        feed: Feed; edit: () => unknown;
        change: (feed: Feed, action: 'pause' | 'resume' | 'remove', text: string) => Promise<unknown>;
    }
    let { feed, edit, change }: Props = $props();
    let items = $state<Item[] | null>(null);
    let alive = true;
    const id = $props.id();
    const info = $derived([feed.last ? 'Last: ' + feed.last : '', feed.command ? 'Runs ' + feed.command : '']
        .filter(Boolean).join(' · '));
    onDestroy(() => { alive = false; });

    async function toggle() {
        if (items) {
            items = null;
            return;
        }
        const got = await call<Item[]>('POST', '/panel/feeds/items', { title: feed.title });
        if (alive && told(got)) items = got.data;
    }
</script>

<Row name={feed.title} {info}>
    {#snippet state()}
        <Badge text={feed.paused ? 'Paused' : 'On'} look={feed.paused ? 'warn' : 'good'} />
    {/snippet}
    {#if feed.mine}
        <Button small aria-expanded={items !== null} aria-controls={items ? id : undefined} onclick={toggle}>Items</Button>
    {/if}
    <Button small look="quiet" onclick={() => feed.paused ? change(feed, 'resume', ' resumed.') : change(feed, 'pause', ' paused.')}>{feed.paused ? 'Resume' : 'Pause'}</Button>
    <Menu about={feed.title} acts={[
        feed.mine && { label: 'Edit', run: edit },
        { label: 'Remove', run: () => change(feed, 'remove', ' removed.'), risk: true },
    ]} />
</Row>
{#if items}
    <li {id} aria-live="polite" class="bg-field py-1.5 pr-5 pl-8 sm:pl-10">
        {#if items.length}
            <ul class="border-l border-line-strong pl-4">
                {#each items as item, i (i)}
                    <li class="flex items-center justify-between gap-4 py-1.5">
                        <span class="flex min-w-0 flex-1 flex-wrap justify-between gap-x-4 text-sm">
                            <span class="min-w-0 wrap-anywhere">{item.name}</span>
                            <span class="text-[0.8125rem] text-muted tabular-nums">{item.size ? size(item.size) : ''}</span>
                        </span>
                        <Button small look="quiet" aria-label="Download {item.name}" onclick={() => start(item.link, 'pc', item.name)}>Download</Button>
                    </li>
                {/each}
            </ul>
        {:else}
            <p class="py-2 text-sm text-muted">No items.</p>
        {/if}
    </li>
{/if}
