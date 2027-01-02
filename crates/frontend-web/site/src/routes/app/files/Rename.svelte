<!-- The window that asks for a file's new name. `save` gets the trimmed name once the window is closed; an empty or
     unchanged name does nothing. -->
<script lang="ts">
    import { Button, Dialog, Field } from '#lib/ui/index.ts';

    import type { Entry } from './tree.ts';

    let { entry, close, save }: { entry: Entry; close: () => void; save: (entry: Entry, name: string) => void } = $props();
    let now = $derived(entry.name);

    function submit(event: SubmitEvent) {
        event.preventDefault();
        const file = entry, next = now.trim();
        close();
        if (next && next !== file.name) save(file, next);
    }
    function caret(form: HTMLElement) {
        form.querySelector('input')?.setSelectionRange(now.length, now.length);
    }
</script>

<Dialog open title="Edit File Name" onclose={close}>
    <form id="rename" onsubmit={submit} {@attach caret}>
        <Field label="File name" quiet bind:value={now} autocomplete="off" spellcheck={false} />
    </form>
    {#snippet acts()}
        <Button look="quiet" onclick={close}>Cancel</Button>
        <Button look="main" type="submit" form="rename">Save</Button>
    {/snippet}
</Dialog>
