<!-- A plugin's own settings. `show` asks for them and opens the dialog; `put` saves or resets one and reads them again;
     `fill` puts the answer in the fields, leaving secrets empty. -->
<script lang="ts">
    import { onDestroy, tick } from 'svelte';
    import { call, type Reply } from '#lib/api.ts';
    import { told } from '#lib/state.svelte.ts';
    import { Button, Dialog, Field, None, Select } from '#lib/ui/index.ts';
    import type { Setting } from './types.ts';

    let open = $state(false);
    let name = $state('');
    let found = $state<Setting[]>([]);
    let typed = $state<Record<string, string>>({});
    let note = $state({ text: '', good: true });
    let busy = $state(false);
    let box = $state<HTMLElement>();
    let opened = 0;
    let alive = true;
    onDestroy(() => { alive = false; });

    const url = (plugin: string) => '/panel/plugins/' + encodeURIComponent(plugin) + '/settings';

    function fill(next: Setting[]) {
        found = next;
        typed = Object.fromEntries(next.map((item) => [item.key,
            item.secret ? item.choices[0] ?? '' : item.value ?? item.default ?? '']));
    }

    export async function show(plugin: string) {
        const own = ++opened;
        const first = await call<Setting[]>('POST', url(plugin));
        if (!alive || own !== opened || !told(first)) return;
        name = plugin;
        note = { text: '', good: true };
        busy = false;
        fill(first.data);
        open = true;
    }

    async function put(key: string, value: string | null) {
        const own = opened;
        const tell = (reply: Reply<unknown>) => {
            note = reply.ok ? { text: key + ' saved.', good: true } : { text: reply.error, good: false };
            return reply.ok;
        };
        busy = true;
        const done = await call('PUT', url(name), { key, value });
        if (!alive || own !== opened) return;
        if (!tell(done)) { busy = false; return; }
        const next = await call<Setting[]>('POST', url(name));
        if (!alive || own !== opened) return;
        busy = false;
        if (!tell(next) || !next.ok) return;
        fill(next.data);
        await tick();
        box?.querySelector<HTMLElement>('[data-key="' + CSS.escape(key) + '"] :is(button[aria-haspopup], input:not([aria-hidden]))')?.focus();
    }

    function save(event: SubmitEvent, key: string) {
        event.preventDefault();
        if (typed[key]) put(key, typed[key]);
        else note = { text: 'Type a value first.', good: false };
    }
</script>

<Dialog bind:open title="{name} settings" onclose={() => { opened++; typed = {}; }}>
    <div bind:this={box} class="grid gap-5 divide-y divide-line">
        {#each found as item, i (i)}
            <form data-key={item.key} onsubmit={(event) => save(event, item.key)} class="grid gap-2 not-last:pb-5">
                <div>
                    <b class="text-sm wrap-anywhere">{item.key}</b>
                    <p class="text-[0.8125rem] text-muted wrap-anywhere">{item.description}</p>
                </div>
                {#if item.choices.length}
                    <Select quiet label={item.key} options={[...new Set(item.choices)].map((choice) => ({ value: choice, label: choice }))} bind:value={typed[item.key]} />
                {:else}
                    <Field quiet label={item.key} type={item.secret ? 'password' : 'text'} autocomplete="new-password" bind:value={typed[item.key]}
                        placeholder={item.secret && item.value ? 'Set (' + item.value + ')' : item.default || ''} />
                {/if}
                <div class="flex justify-end gap-2">
                    <Button small type="submit" disabled={busy}>Save</Button>
                    <Button small look="quiet" disabled={busy} onclick={() => put(item.key, null)}>Reset</Button>
                </div>
            </form>
        {:else}
            <None text="Nothing to set." />
        {/each}
    </div>
    <p role="status" class={['text-sm wrap-anywhere empty:hidden', note.good ? 'text-good' : 'text-bad']}>{note.text}</p>
    {#snippet acts()}
        <Button look="quiet" onclick={() => { open = false; opened++; typed = {}; }}>Close</Button>
    {/snippet}
</Dialog>
