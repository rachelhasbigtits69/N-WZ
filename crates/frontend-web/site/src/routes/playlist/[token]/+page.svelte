<!-- The public page of a playlist, opened by its secret link. `load` asks for the list without the helpers that send a
     visitor to sign in; a file plays on its own page or downloads; `gone` names why there is nothing to show. All cards
     share one poster, so `art` drops it everywhere once it fails. -->
<script lang="ts">
    import { onDestroy } from 'svelte';
    import { page } from '$app/state';
    import Down from '@lucide/svelte/icons/arrow-down-to-line';
    import File from '@lucide/svelte/icons/file';
    import Play from '@lucide/svelte/icons/play';
    import { boot } from '#lib/api.ts';
    import { Badge, Button, Theme } from '#lib/ui/index.ts';
    import { size } from '#lib/words.ts';

    interface Item { token: string; name: string; size: number; playable: boolean }
    interface List { name: string; poster: boolean; items: Item[] }

    const brand = String(boot['name'] ?? 'RMLX');
    const base = String(boot['stream_base'] || location.origin);
    const token = encodeURIComponent(page.params['token'] ?? '');
    const left = new AbortController();
    const weigh = (bytes: number) => (bytes ? size(bytes) : 'unknown size');

    let title = $state('Loading');
    let items = $state<Item[]>();
    let art = $state(false);
    let gone = $state<{ head: string; body: string }>();
    const total = $derived((items ?? []).reduce((sum, item) => sum + (item.size || 0), 0));

    async function load() {
        try {
            const reply = await fetch('/api/playlist/' + token, { cache: 'no-store', signal: left.signal });
            if (reply.status === 404) {
                title = 'Playlist unavailable';
                gone = { head: 'This playlist is no longer available', body: 'It was removed, or the link is wrong.' };
                return;
            }
            if (!reply.ok) throw new Error('bad');
            const list: List = await reply.json();
            title = list.name || 'Playlist';
            art = list.poster;
            items = list.items ?? [];
            if (!items.length) gone = { head: 'This playlist is empty', body: 'None of its files are available any more.' };
        } catch {
            if (left.signal.aborted) return;
            title = 'Playlist unavailable';
            gone = { head: 'Could not load this playlist', body: 'The streaming service did not respond. Try again shortly.' };
        }
    }
    load();
    onDestroy(() => left.abort());
</script>

<svelte:head>
    <title>{items ? title : 'Playlist'} · {brand}</title>
    <meta name="referrer" content="no-referrer" />
</svelte:head>

<div data-sveltekit-reload class="mx-auto max-w-[80rem] px-4 pb-16 sm:px-6">
    <header class="flex items-center gap-3 py-4">
        <a href="/" class="flex min-w-0 items-center gap-3 text-lg font-bold"><img src="/assets/logo.svg" alt="" width="36" height="36" /><span class="truncate">{brand}</span></a>
        <span class="min-w-0 flex-1 truncate pl-6 text-right text-[0.8125rem] text-muted max-sm:invisible">{items ? title : ''}</span>
        <Theme />
    </header>
    <main>
        <div aria-live="polite" class="pt-6 pb-6 sm:pt-9">
            <h1 class="wrap-anywhere">{title}</h1>
            {#if items}
                <p class="mt-1 text-sm text-muted">{items.length} {items.length === 1 ? 'file' : 'files'}{total ? ' · ' + weigh(total) : ''}</p>
            {/if}
        </div>
        {#if gone}
            <div role="status" class="grid justify-items-center rounded-card border border-line bg-card px-5 py-16 text-center">
                <b>{gone.head}</b>
                <p class="mt-1 mb-6 text-sm text-muted">{gone.body}</p>
                <Button href="/">Back to {brand}</Button>
            </div>
        {:else}
            <ul aria-busy={!items} class="grid gap-3 sm:grid-cols-[repeat(auto-fill,minmax(15.5rem,1fr))] sm:gap-5">
                {#each items ?? [] as item, at (at)}
                    <li class="relative flex overflow-hidden rounded-card border border-line bg-card transition-colors focus-within:border-line-hover hover:border-line-hover sm:flex-col">
                        <a href={(item.playable ? '/xstrm/' : base + '/dl/') + item.token} title={item.name} class="group flex min-w-0 flex-1 rounded-card focus-visible:-outline-offset-2 sm:flex-col">
                            <span class="relative grid w-28 shrink-0 place-items-center overflow-hidden bg-raised text-faint sm:aspect-video sm:w-auto">
                                {#if art}<img src="/poster/{token}" alt="" loading="lazy" decoding="async" onerror={() => { art = false; }} class="absolute inset-0 size-full object-cover" />{/if}
                                {#if item.playable}
                                    <span class="relative grid size-10 place-items-center rounded-full border border-line-strong bg-float text-text transition-colors group-hover:border-transparent group-hover:bg-accent group-hover:text-on-accent sm:size-12"><Play class="size-4 fill-current sm:size-5" aria-hidden="true" /></span>
                                {:else if !art}
                                    <File class="size-7" strokeWidth={1.5} aria-hidden="true" />
                                {/if}
                                <span class="absolute top-2 left-2 grid h-6 min-w-6 place-items-center rounded-md bg-float px-1.5 text-xs text-muted tabular-nums">{at + 1}</span>
                            </span>
                            <span class="min-w-0 flex-1 py-3 pr-14 pl-4">
                                <span class="line-clamp-2 text-sm leading-snug font-semibold wrap-anywhere">{item.name}</span>
                                <span class="mt-1.5 flex min-h-5.5 items-center gap-2 text-[0.8125rem] text-muted tabular-nums">{weigh(item.size)}{#if !item.playable}<Badge text="file" />{/if}</span>
                            </span>
                        </a>
                        <a href="{base}/dl/{item.token}" download={item.name} title="Download {item.name}" aria-label="Download {item.name}" class="absolute right-2.5 bottom-2.5 grid size-9 place-items-center rounded-field border border-line-strong bg-card text-muted transition-colors hover:bg-hover hover:text-text">
                            <Down class="size-4" aria-hidden="true" />
                        </a>
                    </li>
                {:else}
                    {#each { length: 8 } as _, at (at)}
                        <li class="h-22 animate-pulse rounded-card border border-line bg-card sm:h-56"></li>
                    {/each}
                {/each}
            </ul>
        {/if}
    </main>
</div>
