<!-- Plugins: the installed ones with state, switch and menu, and the marketplace grid. `load` refills the list, `turn`,
     `review`, `update` and `uninstall` act on one, `browse` shows the marketplace, `install` serves it and `Add`. -->
<script lang="ts">
    import { onDestroy, onMount, tick } from 'svelte';
    import { call, get, type Reply } from '#lib/api.ts';
    import { say, sure, told } from '#lib/state.svelte.ts';
    import { Badge, Button, Card as Box, Flip, Menu, None, Row, Rows } from '#lib/ui/index.ts';
    import Add from './Add.svelte';
    import Approval from './Approval.svelte';
    import Settings from './Settings.svelte';
    import type { Card, Entry, Plugin } from './types.ts';

    let plugins = $state<Plugin[] | null>(null);
    let market = $state<{ entries: Entry[]; problems: string[] } | null>(null);
    let on = $state<Record<string, boolean>>({});
    let busy = $state<Record<string, boolean>>({});
    let approval = $state<Approval>();
    let settings = $state<Settings>();
    let add = $state<Add>();
    let shelf = $state<HTMLElement>();
    let installed = $state<HTMLElement>();
    let alive = true;
    onDestroy(() => { alive = false; });
    onMount(() => { load(); });

    const act = <T = null>(name: string, action: string) => call<T>('POST', '/panel/plugins/act', { name, action });
    const LOOKS = { Enabled: 'good', Disabled: 'plain', Unapproved: 'warn', Failed: 'bad' } as const;

    const refocus = () => { if (document.activeElement === document.body) installed?.focus(); };

    async function load() {
        const reply = await get<Plugin[]>('/panel/plugins');
        if (!alive || !told(reply)) return;
        for (const plugin of reply.data) on[plugin.name] = plugin.state !== 'Disabled';
        plugins = reply.data;
    }

    async function again(text: string) {
        await load();
        if (alive) say(text, true);
    }

    async function turn(name: string, now: boolean) {
        busy[name] = true;
        const done = await act(name, now ? 'enable' : 'disable');
        if (!alive) return;
        if (told(done)) await again(name + (now ? ' is on after a restart.' : ' is off after a restart.'));
        else on[name] = !now;
        busy[name] = false;
    }

    async function review(name: string) {
        const asked = await act<Card>(name, 'card');
        if (alive && told(asked)) approval?.show(asked.data);
    }

    async function update(name: string) {
        const asked = await act<Card>(name, 'update');
        if (!alive || !told(asked)) return;
        await load();
        if (!alive) return;
        if (asked.data?.asks) approval?.show(asked.data, name + ' updated.');
        else say(name + ' updated.', true);
    }

    async function uninstall(name: string) {
        if (!await sure('Uninstall ' + name + ' and remove its data?', 'Uninstall') || !alive) return;
        const done = await act(name, 'uninstall');
        if (!alive || !told(done)) return;
        await again(name + ' uninstalled.');
        installed?.focus();
    }

    async function install(from: string, source: string | File, pick: string | null,
        tell: (reply: Reply<unknown>) => boolean, done: () => void) {
        const reply = typeof source === 'string'
            ? await call<Card>('POST', '/panel/plugins', { from, source, pick })
            : await call<Card>('POST', '/panel/plugins/file?' + new URLSearchParams({ pick: pick || '' }),
                source, 'application/octet-stream');
        if (!alive || !tell(reply) || !reply.ok) return;
        done();
        await load();
        if (!alive) return;
        const news = 'Installed. Check what it asks for.';
        if (reply.data?.asks) { say(); approval?.show(reply.data, news); }
        else say(news, true);
    }

    async function browse() {
        say('Loading…', true);
        const found = await get<{ entries: Entry[]; problems: string[] }>('/panel/plugins/market');
        if (!alive || !told(found)) return;
        market = found.data;
        await tick();
        shelf?.scrollIntoView({ block: 'nearest' });
    }

    async function fetchEntry(item: Entry) {
        say('Installing…', true);
        await install('market', item.id, null, told, () => { item.installed = true; });
    }
</script>

<div class="mb-3 flex flex-wrap items-center justify-between gap-3">
    <h2>Installed</h2>
    <div class="flex flex-wrap gap-2">
        <Button onclick={browse}>Browse the marketplace</Button>
        <Button look="main" onclick={() => add?.show()}>Add a plugin</Button>
    </div>
</div>
<div bind:this={installed} tabindex="-1" class="outline-none">
    {#if plugins?.length}
        <Rows>
            {#each plugins as plugin (plugin.name)}
                {const name = $derived(plugin.name)}
                {const kind = $derived(typeof plugin.state === 'string' ? plugin.state : 'Failed')}
                <Row name={name + ' ' + plugin.version} info={plugin.description}>
                    {#snippet state()}
                        <Badge text={kind === 'Unapproved' ? 'Needs approval' : kind} look={LOOKS[kind]} />
                        {#if typeof plugin.state !== 'string' && plugin.state.Failed}
                            <p class="w-full text-[0.8125rem] text-bad wrap-anywhere">Failed: {plugin.state.Failed}</p>
                        {/if}
                    {/snippet}
                    {#if kind === 'Unapproved'}
                        <Button small onclick={() => review(name)}>Review</Button>
                    {:else}
                        <Flip label={name + ' on'} bind:checked={on[name]} disabled={busy[name]} onchange={(now) => turn(name, now)} />
                    {/if}
                    <Menu about={name} acts={[
                        { label: 'Settings', run: () => settings?.show(name) },
                        { label: 'Update', run: () => update(name) },
                        { label: 'Uninstall', run: () => uninstall(name), risk: true },
                    ]} />
                </Row>
            {/each}
        </Rows>
    {:else if plugins}
        <None text="No plugins yet." />
    {/if}
</div>

<div bind:this={shelf} aria-live="polite">
    {#if market}
        <h2 class="mt-6 mb-3">Marketplace</h2>
        <div class="grid grid-cols-[minmax(0,1fr)] gap-4">
            {#each market.problems as why, i (i)}<div class="min-w-0 wrap-anywhere"><None text={why} /></div>{/each}
            {#if market.entries.length}
                <ul class="grid grid-cols-[repeat(auto-fill,minmax(min(17rem,100%),1fr))] gap-4">
                    {#each market.entries as item, i (i)}
                        <li class="grid">
                            <Box class="grid-rows-[auto_1fr_auto] justify-items-start gap-2.5!">
                                <b class="wrap-anywhere">{item.name} {item.version}</b>
                                <p class="text-[0.8125rem] text-muted wrap-anywhere">{item.description}</p>
                                {#if item.installed}
                                    <Badge text="Installed" look="good" />
                                {:else}
                                    <Button small onclick={() => fetchEntry(item)}>Install</Button>
                                {/if}
                            </Box>
                        </li>
                    {/each}
                </ul>
            {:else}
                <None text="Nothing to show." />
            {/if}
        </div>
    {/if}
</div>

<Approval bind:this={approval} {act} {again} closed={refocus} />
<Settings bind:this={settings} />
<Add bind:this={add} {install} />
