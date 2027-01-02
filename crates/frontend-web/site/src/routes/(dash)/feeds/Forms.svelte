<!-- The two dialogs of the feeds page, `add` and `edit`. Each keeps the server's error inside and stays open until the
     change is made; `again` then reloads the list. -->
<script lang="ts">
    import { onDestroy } from 'svelte';
    import { call, type Reply } from '#lib/api.ts';
    import { say } from '#lib/state.svelte.ts';
    import { Button, Dialog, Field } from '#lib/ui/index.ts';
    import type { Feed } from './types.ts';

    let { again }: { again: (text: string) => Promise<unknown> } = $props();
    let open = $state(false);
    let editing = $state<string | null>(null);
    let title = $state('');
    let link = $state('');
    let flags = $state('');
    let wrong = $state('');
    let busy = $state(false);
    let opened = 0;
    let alive = true;
    onDestroy(() => { alive = false; });

    function show(name: string | null) {
        opened++;
        editing = name;
        title = link = flags = wrong = '';
        busy = false;
        open = true;
    }
    export const add = () => show(null);
    export const edit = (feed: Feed) => show(feed.title);

    async function addFeed(): Promise<[Reply<unknown>, string]> {
        say('Adding…', true);
        const name = title;
        const line = [title.trim(), link.trim(), flags.trim()].join(' ').trim();
        const done = await call<{ empty: boolean }>('POST', '/panel/feeds', { line });
        if (alive) say();
        const empty = ' added, but it has no items. Check that the link is a feed.';
        return [done, done.ok ? name + (done.data.empty ? empty : ' added.') : ''];
    }

    async function editFeed(name: string): Promise<[Reply<unknown>, string]> {
        const done = await call('POST', '/panel/feeds/edit', { line: name + ' ' + flags });
        return [done, name + ' changed.'];
    }

    async function send(event: SubmitEvent) {
        event.preventDefault();
        const own = opened;
        busy = true;
        wrong = '';
        const [done, text] = await (editing === null ? addFeed() : editFeed(editing));
        if (!alive) return;
        if (own === opened) {
            busy = false;
            if (done.ok) open = false;
            else wrong = done.error;
        }
        if (done.ok) await again(text);
    }
</script>

<Dialog
    bind:open title={editing === null ? 'Add a feed' : 'Edit ' + editing}
    about={editing === null ? '' : 'New options: -c command, -inf words, -exf words, -stv true.'}
>
    <form onsubmit={send} class="grid gap-4">
        {#if editing === null}
            <Field label="Title (one word)" pattern={'\\S+'} required autocomplete="off" bind:value={title} />
            <Field label="Feed link" type="url" required bind:value={link} />
            <Field label="Options (not required)" placeholder="-c /mirror -inf 1080p" autocomplete="off" bind:value={flags} />
        {:else}
            <Field label="Options" required autocomplete="off" bind:value={flags} />
        {/if}
        {#if wrong}<p role="alert" class="text-[0.8125rem] text-bad">{wrong}</p>{/if}
        <div class="flex flex-wrap justify-end gap-2">
            <Button look="quiet" onclick={() => { open = false; }}>Go back</Button>
            <Button look="main" type="submit" disabled={busy}>{editing === null ? 'Add feed' : 'Save options'}</Button>
        </div>
    </form>
</Dialog>
