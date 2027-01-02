<!-- Torrent search: the form (text, site, mode), the number found, and result rows with Download and To cloud. -->
<script lang="ts">
    import { onDestroy, onMount } from 'svelte';
    import { call, get } from '#lib/api.ts';
    import { say, start, told } from '#lib/state.svelte.ts';
    import { Button, Field, None, Rows, Select } from '#lib/ui/index.ts';
    import { size } from '#lib/words.ts';

    interface Hit {
        name: string; size: number | null; seeders: number | null; leechers: number | null;
        magnet: string | null; link: string | null;
    }

    let sites = $state<{ value: string; label: string }[]>([]);
    let setUp = $state<boolean | null>(null);
    let site = $state('');
    let mode = $state('Search');
    let text = $state('');
    let busy = $state(false);
    let hits = $state<Hit[] | null>(null);
    let alive = true;
    const modes = ['Search', 'Trending', 'Recent'].map((name) => ({ value: name, label: name }));
    const count = $derived(hits ? hits.length + (hits.length === 1 ? ' result' : ' results') : '');
    onDestroy(() => { alive = false; });

    onMount(async () => {
        const reply = await get<[string, string[]][]>('/panel/search/sites');
        if (!alive || !told(reply)) return;
        sites = reply.data.flatMap(([provider, names]) => [
            { value: JSON.stringify([provider, '']), label: provider + ': every site' },
            ...names.map((name) => ({ value: JSON.stringify([provider, name]), label: provider + ': ' + name })),
        ]);
        site = sites[0]?.value ?? '';
        setUp = sites.length > 0;
    });

    async function search(event: SubmitEvent) {
        event.preventDefault();
        busy = true;
        const [provider, at] = JSON.parse(site) as [string, string];
        say('Searching…', true);
        const found = await call<Hit[]>('POST', '/panel/search', { text, provider, site: at || null, mode });
        busy = false;
        if (alive && told(found)) hits = found.data;
    }
</script>

{#if setUp === false}
    <None text="Torrent search isn’t set up. The owner can set SEARCH_API_LINK or search plugins in Bot settings." />
{:else if setUp}
    <form onsubmit={search} class="flex flex-wrap items-end gap-3 rounded-card border border-line bg-card p-4 sm:p-5">
        <Field label="What to find" type="search" placeholder="What to find" bind:value={text} class="min-w-0 flex-[1_1_20rem]" />
        <Select label="Site" options={sites} bind:value={site} class="w-full sm:w-64" />
        <Select label="Show" options={modes} bind:value={mode} class="w-full sm:w-40" />
        <Button look="main" type="submit" disabled={busy} class="w-full px-7 sm:w-auto">Search</Button>
    </form>
    <p aria-live="polite" class="mt-4 mb-2 min-h-6 text-[0.8125rem] text-muted">{count}</p>
    {#if hits && !hits.length}
        <None text="Nothing found." />
    {:else if hits}
        <Rows>
            {#each hits as hit, i (i)}
                {const link = $derived(hit.magnet || hit.link)}
                <li class="grid items-center gap-x-8 gap-y-2 px-5 py-3.5 xl:grid-cols-[minmax(0,1fr)_auto_13rem]">
                    <b class="min-w-0 wrap-anywhere">{hit.name}</b>
                    <div class="flex flex-wrap gap-x-4 text-[0.8125rem] text-muted tabular-nums xl:grid xl:grid-cols-[5.5rem_7rem_7rem] xl:text-right">
                        <span>{hit.size ? size(hit.size) : ''}</span>
                        <span>{hit.seeders !== null ? hit.seeders + ' seeders' : ''}</span>
                        <span>{hit.leechers !== null ? hit.leechers + ' leechers' : ''}</span>
                    </div>
                    <div class="flex gap-2 xl:justify-end">
                        {#if link}
                            <Button small onclick={() => start(link, 'pc', hit.name)}>Download</Button>
                            <Button small look="quiet" onclick={() => start(link, 'cloud', hit.name)}>To cloud</Button>
                        {/if}
                    </div>
                </li>
            {/each}
        </Rows>
    {/if}
{/if}
