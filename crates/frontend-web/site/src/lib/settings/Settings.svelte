<!-- A settings page: `user` for one's own with backup, `bot` for the bot's. The filter, the groups on the left under
     headings (a list on small screens) with a mark where text isn't saved, and the rows. Changed gathers the user's own values
     and all that was edited or saved since the page opened. Rows are built once and only hidden, so edits stay and
     the filter is fast. -->
<script lang="ts">
    import { onDestroy } from 'svelte';
    import { SvelteSet } from 'svelte/reactivity';
    import { get, values } from '#lib/api.ts';
    import { told } from '#lib/state.svelte.ts';
    import { Field, None, Select } from '#lib/ui/index.ts';
    import Backup from './Backup.svelte';
    import Stored from './Stored.svelte';
    import Value from './Value.svelte';
    import { heading, parts, sorted, spoken, type Field as Setting, type Group, type Kind } from './words.ts';

    const BACKUP = 'Back up and reset', CHANGED = 'Changed';
    let { kind }: { kind: Kind } = $props();
    let groups = $state.raw<Group[]>([]);
    let error = $state(''), find = $state(''), open = $state(''), turn = $state(0), stuck = $state(false);
    let top = $state<HTMLElement>();
    let asked = 0, gone = false;
    const edits = new SvelteSet<string>(), saved = new SvelteSet<string>();
    onDestroy(() => { gone = true; });

    const load = () => get<Group[]>('/panel/settings/' + kind);
    async function begin() {
        const [reply] = await Promise.all([load(), values(kind === 'user' ? '/settings' : '/bot')]);
        if (gone) return;
        if (!told(reply)) { error = reply.error; return; }
        groups = sorted(reply.data);
        open = groups[0]?.name ?? '';
    }
    async function fetched(all = false) {
        const own = ++asked;
        const reply = await load();
        if (gone || own !== asked || !reply.ok) return;
        groups = sorted(reply.data);
        if (all) turn++;
    }
    async function changed(key: string) {
        saved.add(key);
        await fetched();
    }
    void begin();

    const fields = $derived(groups.flatMap((group) => group.fields));
    const index = $derived(fields.map((field) => ({ field, text: spoken(field) })));
    const words = $derived(find.toLowerCase().split(/\s+/).filter(Boolean));
    const mine = $derived(fields.filter(({ key, own, kind: is, value }) =>
        own || saved.has(key) || edits.has(key) || (kind === 'user' && is === 'file' && value)));
    const hits = $derived.by((): Set<Setting> => {
        if (words.length) return new Set(index.filter(({ text }) => words.every((word) => text.includes(word))).map(({ field }) => field));
        return new Set(open === CHANGED ? mine : groups.find((group) => group.name === open)?.fields);
    });
    const menu = $derived([{ name: '', groups: [CHANGED] }, ...parts([...groups.map((group) => group.name), ...(kind === 'user' ? [BACKUP] : [])])]);
    const options = $derived([...(words.length ? [{ value: '', label: 'All groups' }] : []),
        ...menu.flatMap((part) => part.groups.map((value) => ({ value, part: part.name, label: value === CHANGED ? CHANGED + ' (' + mine.length + ')' : heading(value) })))]);

    function up() {
        if (top && top.getBoundingClientRect().top < 0) top.scrollIntoView();
    }
    function choose(name: string) {
        if (!name) return;
        open = name;
        find = '';
        up();
    }
</script>

<svelte:window onscroll={() => { stuck = (top?.getBoundingClientRect().top ?? 99) < 60; }} />

{#if error}
    <None text={error} />
{:else if groups.length}
    <div bind:this={top} class="max-lg:scroll-mt-16">
        <div class={['sticky top-15 z-10 -mx-1 flex flex-wrap items-center gap-x-4 gap-y-2 bg-bg px-1 py-3 lg:top-0', stuck && 'max-lg:shadow-[0_-4rem_0_var(--bg)]']}>
            <Field quiet label="Find a setting" placeholder="Find a setting" type="search" autocomplete="off" class="flex-[1_1_9rem] lg:max-w-[30rem]" bind:value={find} oninput={up} />
            <Select quiet label="Group" class="flex-[1_1_9rem] lg:hidden" {options} value={words.length ? '' : open} onchange={choose} />
            <p role="status" class="text-[0.8125rem] text-muted empty:hidden max-lg:basis-full">{words.length ? hits.size + (hits.size === 1 ? ' setting' : ' settings') + ' found' : ''}</p>
        </div>
        <div class="mt-2 grid items-start gap-9 lg:grid-cols-[13rem_minmax(0,1fr)]">
            <nav aria-label="Setting groups" class="sticky top-20 grid max-h-[calc(100dvh-6rem)] gap-0.5 overflow-y-auto max-lg:hidden">
                {#each menu as part (part.name)}
                    {#if part.name}<h2 class="mt-4 px-3 pb-1 text-[0.8125rem] font-semibold text-accent-text">{part.name}</h2>{/if}
                    {#each part.groups as name (name)}
                    <button
                        type="button" aria-current={!words.length && name === open ? 'true' : undefined} onclick={() => choose(name)}
                        class="flex min-h-8 items-center justify-between gap-2 rounded-field px-3 text-left text-sm text-muted transition-colors hover:bg-tint hover:text-text focus-visible:-outline-offset-2 aria-[current]:bg-accent-soft aria-[current]:font-semibold aria-[current]:text-text"
                    >
                        {name === CHANGED ? name : heading(name)}
                        {#if name === CHANGED}
                            <span class="text-xs font-normal text-faint">{mine.length}</span>
                        {:else if groups.find((group) => group.name === name)?.fields.some((field) => edits.has(field.key))}
                            <i class="size-1.75 shrink-0 rounded-full bg-accent"></i><span class="sr-only">Not saved</span>
                        {/if}
                    </button>
                    {/each}
                {/each}
            </nav>
            <div class="@container grid min-w-0 gap-7">
                {#each groups as group (group.name)}
                    <section aria-label={heading(group.name)} hidden={!group.fields.some((field) => hits.has(field))} class="[&[hidden]]:hidden">
                        <h2 class="mb-3">{heading(group.name)}</h2>
                        <ul class="overflow-hidden rounded-card border border-line bg-card">
                            {#each group.fields as field (field.key + ' ' + turn)}
                                {#if field.kind === 'file'}
                                    <Stored {kind} {field} hidden={!hits.has(field)} onsaved={changed} />
                                {:else}
                                    <Value {kind} {field} {edits} hidden={!hits.has(field)} onsaved={changed} />
                                {/if}
                            {/each}
                        </ul>
                    </section>
                {/each}
                {#if kind === 'user'}
                    <section aria-label={BACKUP} hidden={words.length > 0 || open !== BACKUP} class="[&[hidden]]:hidden">
                        <h2 class="mb-3">{BACKUP}</h2>
                        <ul class="overflow-hidden rounded-card border border-line bg-card"><Backup again={() => fetched(true)} /></ul>
                    </section>
                {/if}
                {#if words.length && !hits.size}
                    <None text="No setting matches. Try another word, or part of the setting’s name." />
                {:else if !words.length && open === CHANGED && !mine.length}
                    <None text="Nothing changed yet." />
                {/if}
            </div>
        </div>
    </div>
{/if}
