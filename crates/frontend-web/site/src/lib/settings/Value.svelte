<!-- One setting with the control its kind needs. A switch saves at once, the rest show Undo and Save once edited.
     `edits`: the keys with unsaved text, kept up to date here; `onsaved`: asks the page for the server's new values.
     New values from the server replace the shown one unless it is being edited or saved. -->
<script lang="ts">
    import { onDestroy, untrack } from 'svelte';
    import { call } from '#lib/api.ts';
    import { say, sure, told } from '#lib/state.svelte.ts';
    import { Button, Field, Flip, Select } from '#lib/ui/index.ts';
    import Item from './Item.svelte';
    import { limits, listed, read, risk, shown } from './value.ts';
    import { help, marks, title, type Field as Setting, type Kind } from './words.ts';

    interface Props { kind: Kind; field: Setting; edits: Set<string>; hidden: boolean; onsaved: (key: string) => Promise<void> }
    let { kind, field, edits, hidden, onsaved }: Props = $props();
    const id = $props.id();
    let start = $state(''), draft = $state(''), on = $state(false);
    let busy = false, gone = false;
    let item = $state<HTMLElement>();
    onDestroy(() => { gone = true; });

    const bool = $derived(field.kind === 'bool');
    const typed = $derived(!bool && draft !== start);
    const name = $derived(title(field.key));
    const label = $derived(name + ' (' + field.key + ')');
    const set = $derived(field.own);
    const choices = $derived([...(start ? [] : ['']), ...(field.choices ?? [])]
        .map((value) => ({ value, label: value || 'Not set' })));
    const empty = $derived.by(() => {
        if (listed(field)) return 'One a line';
        if (!field.secret || !field.value) return 'Not set';
        return 'Set (' + field.value + ')' + (field.edit ? '. Type a new one to change it' : '');
    });
    const rows = $derived(listed(field) ? Math.min(6, start ? start.split('\n').length + 1 : 1) : field.kind === 'code' ? 3 : undefined);

    $effect.pre(() => {
        void field;
        untrack(() => { if (!busy) { on = field.value === true; if (!typed) undo(); else start = shown(field); } });
    });
    $effect(() => {
        const key = field.key;
        if (typed) edits.add(key);
        return () => { edits.delete(key); };
    });

    function undo() {
        if (!busy) start = draft = shown(field);
    }
    const focus = () => item?.querySelector<HTMLElement>('form input, form textarea, form button')?.focus({ preventScroll: true });

    async function save(value: unknown, question = '') {
        if (busy) return;
        busy = true;
        const back = () => { busy = false; on = field.value === true; };
        const sent = draft, why = risk(kind, field, value);
        if (why || question) {
            const yes = await sure(question || 'Change ' + field.key + '?', question ? 'Reset' : 'Save', why);
            if (!yes || gone) { back(); return; }
        }
        const reply = await call('PUT', '/panel/settings/' + kind + '/' + field.key, { value });
        const good = field.key + (value === null ? ' is back to its default.' : ' saved.')
            + (field.restart ? ' Restart RMLX to use it.' : '');
        if (!told(reply, good)) { back(); return; }
        if (gone) return;
        if (item?.contains(document.activeElement)) focus();
        if (field.secret && draft === sent) draft = '';
        start = field.secret ? '' : sent;
        busy = false;
        await onsaved(field.key);
    }
    function submit(event: SubmitEvent) {
        event.preventDefault();
        if (!typed) return;
        const value = read(field, draft);
        if (value === undefined) { say('That isn’t a value ' + field.key + ' can have.'); return; }
        if (value === '' && field.secret) { say('Type a value first.'); return; }
        void save(value === '' && field.reset ? null : value);
    }
    function flip(now: boolean) {
        if (busy) on = !now;
        else void save(now);
    }
</script>

<Item
    bind:item {name} {hidden} key={field.key} info={help(field)} about="{id}-about" marks={marks(field)} fit={bool ? 'switch' : undefined}
    onreset={field.edit && field.reset && set && (() => save(null, 'Reset ' + field.key + '?'))}
>
    <form novalidate onsubmit={submit} class="grid min-w-0 gap-2.5" role="group" aria-label={label} aria-describedby={field.help ? id + '-about' : undefined}>
        {#if bool}
            <Flip {label} bind:checked={on} disabled={!field.edit} onchange={flip} />
        {:else if field.choices}
            <Select quiet {label} options={choices} bind:value={draft} disabled={!field.edit} />
        {:else}
            <Field
                quiet {label} {rows} bind:value={draft} type={field.secret ? 'password' : 'text'} placeholder={empty}
                autocomplete={field.secret ? 'new-password' : 'off'} spellcheck={false} disabled={!field.edit} hint={typed ? limits(field) : ''}
            />
        {/if}
        {#if typed}
            <div class="flex justify-end gap-2">
                <Button small look="quiet" onclick={() => { undo(); focus(); }}>Undo</Button>
                <Button small look="main" type="submit">Save</Button>
            </div>
        {/if}
    </form>
</Item>
