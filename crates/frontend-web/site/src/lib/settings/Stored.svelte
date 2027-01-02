<!-- A setting that is a stored file: whether there is one, and buttons to choose, replace or remove it. `onsaved`
     asks the page for the server's new values. -->
<script lang="ts">
    import { onDestroy } from 'svelte';
    import { call, type Reply } from '#lib/api.ts';
    import { sure, told } from '#lib/state.svelte.ts';
    import { Badge, Button } from '#lib/ui/index.ts';
    import Item from './Item.svelte';
    import { help, marks, title, type Field, type Kind } from './words.ts';

    interface Props { kind: Kind; field: Field; hidden: boolean; onsaved: (key: string) => Promise<void> }
    let { kind, field, hidden, onsaved }: Props = $props();
    let busy = false, gone = false;
    let item = $state<HTMLElement>(), pick = $state<HTMLInputElement>();
    onDestroy(() => { gone = true; });

    const url = $derived('/panel/files/' + kind + '/' + encodeURIComponent(field.key));
    const have = $derived(kind === 'user' ? (field.value ? 'Stored' : 'Not set') : field.state);
    const whole = $derived(field.key === 'config.toml');
    const choose = $derived(have === 'Stored' || whole ? 'Replace' : 'Choose file');

    async function send(question: string, yes: string, good: string, run: () => Promise<Reply<unknown>>) {
        if (busy) return;
        busy = true;
        try {
            if (question && (!await sure(question, yes) || gone)) return;
            if (!told(await run(), good) || gone) return;
        } finally {
            busy = false;
            if (pick) pick.value = '';
        }
        const lost = document.activeElement === document.body || item?.contains(document.activeElement);
        await onsaved(field.key);
        if (lost) item?.querySelector<HTMLElement>('[data-choose]')?.focus({ preventScroll: true });
    }
    function picked() {
        const file = pick?.files?.[0];
        if (file) void send(whole ? 'Replace the whole config.toml with this file?' : '', 'Replace file', field.key + ' stored.',
            () => call('PUT', url, file, 'application/octet-stream'));
    }
    const remove = () => send('Remove ' + field.key + '?', 'Remove', field.key + ' removed.', () => call('DELETE', url));
</script>

<Item bind:item name={title(field.key)} key={field.key} info={help(field)} marks={marks(field)} fit="buttons" {hidden}>
    <div class="flex flex-wrap items-center justify-end gap-2">
        {#if have}<Badge text={have} look={have === 'Stored' ? 'good' : 'plain'} />{/if}
        {#if field.edit}
            <input bind:this={pick} type="file" hidden aria-label="Choose {field.key}" onchange={picked} />
            {#if !whole && field.value !== false}
                <Button small look="risk" aria-label="Remove {field.key}" onclick={remove}>Remove</Button>
            {/if}
            <Button small data-choose aria-label="{choose}: {field.key}" onclick={() => pick?.click()}>{choose}</Button>
        {/if}
    </div>
</Item>
