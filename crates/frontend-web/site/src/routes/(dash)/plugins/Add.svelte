<!-- The dialog that installs a plugin: from GitHub, a link to a .zip, or a file from this device. `show` opens it
     empty, `send` hands one of the two forms to `install` and keeps what it answers inside the dialog. -->
<script lang="ts">
    import type { Reply } from '#lib/api.ts';
    import { Button, Dialog, Field, Select } from '#lib/ui/index.ts';

    interface Props {
        install: (from: string, source: string | File, pick: string | null,
            tell: (reply: Reply<unknown>) => boolean, done: () => void) => Promise<unknown>;
    }
    let { install }: Props = $props();
    let open = $state(false);
    let from = $state('github');
    let source = $state('');
    let pick = $state('');
    let files = $state<FileList>();
    let note = $state({ text: '', good: true });
    let busy = $state('');
    let opened = $state(0);
    const WHERE = [{ value: 'github', label: 'GitHub' }, { value: 'url', label: 'Link to a .zip' }];

    export function show() {
        opened++;
        from = 'github';
        source = pick = busy = '';
        files = undefined;
        note = { text: '', good: true };
        open = true;
    }

    async function send(event: SubmitEvent, kind: 'source' | 'file') {
        event.preventDefault();
        const own = opened;
        const chosen = kind === 'file' ? files?.[0] : source;
        if (chosen === undefined) return;
        busy = kind;
        note = { text: 'Installing…', good: true };
        await install(kind === 'file' ? 'file' : from, chosen, pick || null, (reply) => {
            if (own === opened) note = reply.ok ? { text: '', good: true } : { text: reply.error, good: false };
            return reply.ok;
        }, () => { if (own === opened) open = false; });
        if (own === opened) busy = '';
    }
</script>

<Dialog bind:open title="Add a plugin">
    <Field label="Plugin name" placeholder="Only if it holds several" autocomplete="off" bind:value={pick} />
    <form onsubmit={(event) => send(event, 'source')} class="grid gap-3.5">
        <Select label="Where from" options={WHERE} bind:value={from} />
        <Field label="owner/repo or link" placeholder="owner/repo or link" required autocomplete="off" bind:value={source} />
        <Button look="main" type="submit" class="justify-self-end" disabled={busy === 'source'}>Install</Button>
    </form>
    <form onsubmit={(event) => send(event, 'file')} class="grid gap-3.5 border-t border-line pt-4">
        {#key opened}
            <label class="grid gap-1.5 text-[0.8125rem] text-muted">
                Or a plugin .zip from this device
                <input type="file" accept=".zip" required bind:files class="w-full min-w-0 rounded-field border border-line-strong bg-field p-2 text-sm text-text file:mr-3 file:cursor-pointer file:rounded-[7px] file:border file:border-line-strong file:bg-raised file:px-3 file:py-1.5 file:font-sans file:text-[0.8125rem] file:font-semibold file:text-text hover:border-line-hover" />
            </label>
        {/key}
        <Button type="submit" class="justify-self-end" disabled={busy === 'file'}>Install file</Button>
    </form>
    <p role="status" class={['text-sm wrap-anywhere empty:hidden', note.good ? 'text-good' : 'text-bad']}>{note.text}</p>
    {#snippet acts()}
        <Button look="quiet" onclick={() => { open = false; }}>Close</Button>
    {/snippet}
</Dialog>
