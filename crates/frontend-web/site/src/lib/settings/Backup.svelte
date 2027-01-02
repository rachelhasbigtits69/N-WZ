<!-- The user's settings as a whole: export to a file under a passphrase, import it again, and reset everything.
     `again` asks the page to show the server's values anew. -->
<script lang="ts">
    import { onDestroy } from 'svelte';
    import { call } from '#lib/api.ts';
    import { say, sure, told } from '#lib/state.svelte.ts';
    import { Button, Field } from '#lib/ui/index.ts';
    import Item from './Item.svelte';

    let { again }: { again: () => Promise<void> } = $props();
    let out = $state(''), back = $state(''), chosen = $state<FileList>(), busy = $state(false), gone = false;
    onDestroy(() => { gone = true; });

    async function run(event: SubmitEvent, act: () => Promise<void>) {
        event.preventDefault();
        if (busy) return;
        busy = true;
        try { await act(); } finally { busy = false; }
    }
    async function save() {
        const reply = await call('POST', '/panel/export', { passphrase: out });
        if (!told(reply, 'Exported. Keep the passphrase: the file can’t be opened without it.')) return;
        const text = typeof reply.data === 'string' ? reply.data : JSON.stringify(reply.data);
        const url = URL.createObjectURL(new Blob([text]));
        Object.assign(document.createElement('a'), { href: url, download: 'rmlx-settings.json' }).click();
        setTimeout(() => URL.revokeObjectURL(url), 1000);
        out = '';
    }
    async function restore() {
        const file = await chosen?.[0]?.text();
        if (file === undefined) return;
        const reply = await call<{ restored: number; left_out: string[] }>('POST', '/panel/import', { passphrase: back, file });
        if (!reply.ok) { say(reply.error); return; }
        back = '';
        chosen = new DataTransfer().files;
        if (!gone) await again();
        const { restored, left_out: left } = reply.data;
        say(restored + ' settings restored.' + (left.length ? ' Left out: ' + left.join(', ') + '.' : ''), true);
    }
    async function reset() {
        const yes = await sure('Reset all your settings?', 'Reset everything', 'This also removes your stored files. This can’t be undone.');
        if (!yes || gone) return;
        if (told(await call('POST', '/panel/reset'), 'Your settings are back to their defaults.') && !gone) await again();
    }
</script>

{#snippet pass(value: string, change: (value: string) => void)}
    <Field quiet required label="Passphrase" placeholder="Passphrase" type="password" autocomplete="new-password" class="min-w-0 flex-1" bind:value={() => value, (now) => change(String(now ?? ''))} />
{/snippet}

<Item name="Export" info="Save your settings to a file, locked with a passphrase you choose.">
    <form class="flex gap-2" onsubmit={(event) => run(event, save)}>
        {@render pass(out, (value) => { out = value; })}
        <Button type="submit" look="main" disabled={busy} class="min-w-24">Export</Button>
    </form>
</Item>
<Item name="Import" info="Bring settings back from an exported file with its passphrase.">
    <form class="grid gap-2" onsubmit={(event) => run(event, restore)}>
        <label class="flex min-h-10.5 min-w-0 items-center gap-3 rounded-field border border-line-strong bg-field px-3.5 text-[0.9375rem] transition-colors hover:border-line-hover has-focus-visible:outline-2 has-focus-visible:outline-accent">
            <input type="file" required aria-label="Exported file" bind:files={chosen} class="sr-only" />
            <span class="shrink-0 font-semibold">Choose file</span>
            <span class={['min-w-0 truncate', chosen?.[0] ? 'text-muted' : 'text-faint']}>{chosen?.[0]?.name ?? 'Exported file'}</span>
        </label>
        <div class="flex gap-2">
            {@render pass(back, (value) => { back = value; })}
            <Button type="submit" disabled={busy} class="min-w-24">Import</Button>
        </div>
    </form>
</Item>
<Item name="Reset" info="Put every setting back to its default and remove your stored files." fit="buttons">
    <Button look="risk" onclick={reset}>Reset all my settings</Button>
</Item>
