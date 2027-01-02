<!-- The cloud file browser: which cloud and Browse, the listing of a folder or of Drive search results with its path,
     and beside them the find and link tools. `browse` opens a folder, `find` searches Drive, `count`, `remove` act. -->
<script lang="ts">
    import { onDestroy, tick } from 'svelte';
    import { call } from '#lib/api.ts';
    import { say, sure, told } from '#lib/state.svelte.ts';
    import { Button, None, Select } from '#lib/ui/index.ts';
    import { size } from '#lib/words.ts';
    import Listing from './Listing.svelte';
    import Tools from './Tools.svelte';
    import type { Entry, Step } from './types.ts';

    interface Count { name: string; size: number; files: number; folders: number }

    const places = [{ value: 'rclone', label: 'rclone' }, { value: 'drive', label: 'Google Drive' }];
    let place = $state('rclone');
    let trail = $state<Step[]>([]);
    let found = $state<string | null>(null);
    let list = $state<Entry[] | null>(null);
    let shownIn = $state('rclone');
    let box = $state<HTMLElement>();
    let turn = 0;
    let alive = true;
    onDestroy(() => { alive = false; });

    async function show(next: Entry[]) {
        const focused = box?.contains(document.activeElement);
        list = next;
        shownIn = place;
        await tick();
        if (focused) box?.focus();
    }

    async function browse(next: Step[]) {
        const own = ++turn;
        say('Loading…', true);
        const reply = await call<Entry[]>('POST', '/panel/cloud/browse', { place, at: next.at(-1)?.[1] ?? '' });
        if (!alive || own !== turn || !told(reply)) return;
        trail = next;
        await show(reply.data);
    }

    async function find(words: string, fresh = true) {
        const own = ++turn;
        say('Searching…', true);
        const reply = await call<Entry[]>('POST', '/panel/cloud/find', { text: words });
        if (!alive || own !== turn || !told(reply)) return;
        place = 'drive';
        trail = [];
        if (fresh) found = words;
        await show(reply.data);
    }

    function top() {
        found = null;
        return browse([]);
    }

    function results() {
        trail = [];
        return found === null ? undefined : find(found, false);
    }

    function changed() {
        turn++;
        trail = [];
        found = null;
        list = null;
    }

    async function count(body: object) {
        say('Counting…', true);
        const reply = await call<Count>('POST', '/panel/cloud/count', body);
        if (!alive || !told(reply)) return;
        const { name, files, folders } = reply.data;
        say(name + ': ' + size(reply.data.size) + ', ' + files + ' files, ' + folders + ' folders.', true);
    }

    async function remove(body: object, name: string) {
        if (!await sure('Delete ' + name + ' from the cloud?', 'Delete', 'This can’t be undone.') || !alive) return false;
        const done = await call('POST', '/panel/cloud/delete', body);
        return alive && told(done, name + ' deleted.');
    }

    async function drop(entry: Entry) {
        if (!await remove({ place: shownIn, at: entry.id }, entry.name) || !alive) return;
        await (found !== null && !trail.length ? find(found, false) : browse(trail));
        if (!alive) return;
        box?.focus();
        say(entry.name + ' deleted.', true);
    }
</script>

<div class="grid items-start gap-5 xl:grid-cols-[minmax(0,1fr)_21rem]">
    <div class="grid min-w-0 gap-4">
        <div class="flex flex-wrap items-end gap-3 rounded-card border border-line bg-card p-4 sm:p-5">
            <Select label="Which cloud" options={places} bind:value={place} onchange={changed} class="min-w-0 flex-[1_1_12rem] sm:max-w-72" />
            <Button look="main" onclick={top}>Browse</Button>
        </div>
        <div bind:this={box} tabindex="-1" class="min-w-0 outline-none">
            {#if list}
                <Listing
                    {list} {trail} searched={found !== null}
                    {top} {results} {browse} {drop} count={(entry) => count({ place: shownIn, at: entry.id })}
                />
            {:else}
                <None text="Choose a cloud and press Browse to see its files." />
            {/if}
        </div>
    </div>
    <Tools {find} {count} {remove} />
</div>
