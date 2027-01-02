<!-- The torrent and NZB file selector, in Telegram or a browser: totals, folder path, search, sorting, the list and the
     bar that sends the choice. `files` is the server's tree; `changed` counts it again after `pick`, `flip` or a rename;
     `go` opens a folder; `rename` asks the server and shows its answer in a window; `submit` sends the choice, and then
     the page only says what was chosen. -->
<script lang="ts">
    import { onMount, tick } from 'svelte';
    import { on } from 'svelte/events';
    import Check from '@lucide/svelte/icons/check';
    import CircleAlert from '@lucide/svelte/icons/circle-alert';
    import Down from '@lucide/svelte/icons/arrow-down';
    import Loupe from '@lucide/svelte/icons/search';
    import Up from '@lucide/svelte/icons/arrow-up';
    import { boot } from '#lib/api.ts';
    import { Button, Dialog, Field, Theme } from '#lib/ui/index.ts';
    import { size } from '#lib/words.ts';
    import List from './List.svelte';
    import Rename from './Rename.svelte';
    import { ask, close, inside, paint, ready, telegram, why } from './proof.ts';
    import { choose, count, invert, order, whole, type Entry } from './tree.ts';

    let files = $state.raw<Entry[]>([]);
    let path = $state.raw<Entry[]>([]);
    let last = $state.raw<Entry | null>(null);
    let editing = $state.raw<Entry | null>(null);
    let stage = $state<'loading' | 'ready' | 'failed' | 'sent'>('loading');
    let problem = $state('');
    let edit = $state(false);
    let query = $state('');
    let by = $state<'name' | 'size'>('name');
    let up = $state(true);
    let box = $state<{ title: string; about: string } | null>(null);
    let here = $state<HTMLElement>();

    const { all, sums } = $derived(count(files));
    const list = $derived(path.at(-1)?.children ?? files);
    const words = $derived(query.toLowerCase().trim());
    const shown = $derived(order(list, sums, by, up).filter((entry) => entry.name.toLowerCase().includes(words)));

    const home = Boolean(window.opener);

    function fail(text: string) {
        problem = text;
        stage = 'failed';
    }
    const changed = () => { files = [...files]; };

    onMount(() => {
        let left = false;
        (async () => {
            await telegram();
            if (left) return;
            if (!ready()) return fail('Open this page with the Select Files button in the chat. If the link has stopped working, press Select Files in the chat again.');
            const answer = await ask<{ files: Entry[]; engine: string }>('get', 'GET');
            if (left) return;
            if (!answer.ok || !answer.data) return fail(why(answer));
            files = answer.data.files;
            edit = answer.data.engine === 'qbittorrent';
            stage = 'ready';
        })();
        const off = on(window, 'theme', paint);
        return () => { left = true; off(); };
    });

    function pick(entry: Entry, range: boolean) {
        const on = sums.get(entry)?.chosen !== sums.get(entry)?.files;
        const from = range && last ? shown.indexOf(last) : -1, to = shown.indexOf(entry);
        choose(from < 0 ? [entry] : shown.slice(Math.min(from, to), Math.max(from, to) + 1), on);
        last = entry;
        changed();
    }
    function flip(entries: Entry[]) {
        choose(entries, !whole(entries, sums));
        changed();
    }
    async function go(to: Entry[]) {
        path = to;
        await tick();
        scrollTo(0, 0);
        here?.focus({ preventScroll: true });
    }
    function sort(to: 'name' | 'size') {
        up = by === to ? !up : to === 'name';
        by = to;
    }
    async function rename(entry: Entry, name: string) {
        const at = (last: string) => [...path.map((folder) => folder.name), last].join('/');
        const answer = await ask('rename', 'POST', { old_path: at(entry.name), new_path: at(name), type: entry.type });
        if (answer.ok) {
            entry.name = name;
            changed();
        }
        box = answer.ok
            ? { title: 'Success!', about: 'Your Rename has been submitted successfully.' }
            : { title: 'Error', about: answer.data?.error || 'There was an error submitting your Rename. Try Again!.' };
    }
    async function submit() {
        const answer = await ask('selection', 'POST', files);
        if (answer.ok) stage = 'sent';
        else box = { title: 'Error', about: answer.data?.error || 'An error occurred while submitting your selection. Try Again!' };
    }
</script>

{#snippet sorter(name: 'name' | 'size', label: string)}
    <button type="button" aria-pressed={by === name} onclick={() => sort(name)} class="flex min-h-9 items-center gap-1 rounded-field px-2.5 text-[0.8125rem] text-muted transition-colors hover:bg-hover hover:text-text aria-pressed:text-text">
        {label}
        <span class="grid size-3.5 place-items-center">
            {#if by === name && up}<Up class="size-3.5" aria-label="ascending" />{:else if by === name}<Down class="size-3.5" aria-label="descending" />{/if}
        </span>
    </button>
{/snippet}

<svelte:head><title>Torrent File Selector — {boot['name'] ?? 'RMLX'}</title></svelte:head>
<header class="border-b border-line">
    <div class="mx-auto flex h-16 max-w-[62rem] items-center gap-3 px-4">
        <img src="/assets/logo.svg" alt="" width="32" height="32" />
        <h1 class="mr-auto text-base">Torrent Selector</h1>
        <Theme />
    </div>
</header>
<main class="mx-auto max-w-[62rem] px-4 pt-5 pb-28">
    {#if stage === 'loading'}
        <p role="status" class="py-16 text-center text-muted">Loading the files…</p>
    {:else if stage === 'failed'}
        <div role="alert" class="mx-auto mt-12 flex max-w-md gap-3 rounded-card border border-line bg-card p-5 text-sm">
            <CircleAlert class="mt-0.5 size-4.5 shrink-0 text-bad" aria-hidden="true" /><p class="min-w-0 wrap-anywhere">{problem}</p>
        </div>
    {:else if stage === 'sent'}
        <div role="status" class="mx-auto mt-12 grid max-w-md justify-items-center gap-3 rounded-card border border-line bg-card px-6 py-10 text-center">
            <span class="mb-1 grid size-14 place-items-center rounded-full bg-accent-soft text-accent-text"><Check class="size-7" aria-hidden="true" /></span>
            <h2 class="text-xl">{all.chosen === 1 ? 'File selected' : 'Files selected'}</h2>
            <p class="text-sm text-muted tabular-nums">{all.chosen} of {all.files} files · {size(all.taken)}</p>
            <p class="text-sm text-muted">Only these will be downloaded.{home || inside() ? '' : ' You can close this page.'}</p>
            {#if inside()}
                <Button look="main" class="mt-3" onclick={close}>Back to Telegram</Button>
            {:else if home}
                <Button look="main" class="mt-3" onclick={() => window.close()}>Back to Downloads</Button>
            {/if}
        </div>
    {:else}
        <div class="mb-4 flex flex-wrap items-center gap-x-4 gap-y-3">
            <p class="mr-auto text-sm text-muted tabular-nums [&>b]:text-text max-sm:w-full">
                <b>{all.chosen}</b> of <b>{all.files}</b> files · <b>{size(all.taken)}</b> of <b>{size(all.bytes)}</b>
            </p>
            <div class="flex flex-wrap gap-2">
                {#if path.length}<Button look="quiet" small onclick={() => flip(list)}>{list.length && whole(list, sums) ? 'Clear folder' : 'This folder'}</Button>{/if}
                <Button look="quiet" small onclick={() => flip(files)}>{files.length && whole(files, sums) ? 'Clear all' : 'All files'}</Button>
                <Button look="quiet" small onclick={() => { invert(list); changed(); }}>Invert</Button>
            </div>
            <div class="relative w-full">
                <Loupe class="pointer-events-none absolute top-1/2 left-3.5 z-1 size-4 -translate-y-1/2 text-muted" aria-hidden="true" />
                <Field label="Search files" quiet type="search" placeholder="Search files..." bind:value={query} class="[&_input]:pl-10" />
            </div>
        </div>
        <div class="rounded-card border border-line bg-card">
            <div class="sticky top-0 z-10 flex min-h-12 items-center gap-3 rounded-t-card border-b border-line bg-card py-1.5 pr-2 pl-4 sm:pl-5">
                <nav aria-label="Folder path" class="mr-auto flex min-w-0 flex-wrap items-center gap-x-2 text-[0.8125rem] text-faint">
                    {#each path as folder, at (folder.id)}
                        <button type="button" onclick={() => go(path.slice(0, at))} class="min-h-8 max-w-48 truncate rounded-sm text-muted hover:text-text hover:underline">{path[at - 1]?.name ?? 'All files'}</button>
                        <span aria-hidden="true">/</span>
                    {/each}
                    <span bind:this={here} tabindex="-1" aria-current="location" title={path.at(-1)?.name} class="max-w-72 truncate font-semibold text-text outline-none max-sm:max-w-40">{path.at(-1)?.name ?? 'All files'}</span>
                </nav>
                <div class="flex shrink-0">{@render sorter('name', 'Name')}{@render sorter('size', 'Size')}</div>
            </div>
            {#if shown.length}
                <List entries={shown} {sums} {edit} {pick} open={(folder) => go([...path, folder])} rename={(entry) => { editing = entry; }} />
            {:else}
                <p role="status" class="px-4 py-12 text-center text-muted">{list.length ? 'No files match your search.' : 'This folder is empty.'}</p>
            {/if}
        </div>
    {/if}
</main>
{#if stage === 'ready'}
    <div class="fixed inset-x-0 bottom-0 z-20 border-t border-line bg-side">
        <div class="mx-auto flex max-w-[62rem] items-center justify-between gap-4 px-4 pt-3 pb-[calc(0.75rem+env(safe-area-inset-bottom))]">
            <p role="status" class="min-w-0 text-[0.8125rem] text-muted tabular-nums">
                {all.chosen ? `${all.chosen} file${all.chosen === 1 ? '' : 's'} · ${size(all.taken)} selected` : 'Nothing selected'}
            </p>
            <Button look="main" disabled={!all.chosen} onclick={submit}>Submit selection</Button>
        </div>
    </div>
{/if}
{#if editing}
    <Rename entry={editing} close={() => { editing = null; }} save={rename} />
{/if}
{#if box}
    <Dialog open title={box.title} about={box.about} onclose={() => { box = null; }}>
        {#snippet acts()}<Button look="main" onclick={() => { box = null; }}>Okay</Button>{/snippet}
    </Dialog>
{/if}
