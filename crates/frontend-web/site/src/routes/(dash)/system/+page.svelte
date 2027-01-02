<!-- System: meters and facts repainted every 3 s (`paint`), busiest programs, missing tools, for admins the log
     and Restart, for the owner updates and the audit. `restart` asks, restarts and waits for `/health`; `update`
     installs. -->
<script lang="ts">
    import { onDestroy, onMount } from 'svelte';
    import { call, get } from '#lib/api.ts';
    import { admin, app, say, sure, told } from '#lib/state.svelte.ts';
    import { Button, Card, Row, Rows } from '#lib/ui/index.ts';
    import { age, size } from '#lib/words.ts';
    import Audit from './Audit.svelte';
    import Log from './Log.svelte';
    import Meter from './Meter.svelte';

    interface System {
        cpu: number; cores: number; net: [number, number];
        top: { name: string; cpu: number; mem: number }[]; missing: Record<string, string[]>;
    }
    interface Stats { uptime: number; rss: number; ram?: [number, number]; disk: [number, number]; system?: System }

    let stats = $state<Stats | null>(null);
    let system = $state<System | null>(null);
    const boss = $derived(admin());
    const owner = $derived(app.who.role === 'Owner');
    const missing = $derived(Object.entries(system?.missing ?? {}).filter(([, tools]) => tools.length));
    const facts = $derived([
        ['Telegram', !app.who.role ? '–' : app.who.telegram ? 'Connected as ' + app.who.telegram : 'Not connected'],
        ['Version', app.who.version ?? '–'],
        ['Running for', stats ? age(stats.uptime) : '–'],
        ['RMLX memory', stats ? size(stats.rss) : '–'],
        ...(system ? [['Network since start', ['↓ ' + size(system.net[0]), '↑ ' + size(system.net[1])].map((way) => way.replaceAll(' ', '\u00a0')).join('  ')]] : []),
    ]);
    const used = ([part, total]: [number, number]) => total ? part / total * 100 : 0;
    const of = ([part, total]: [number, number]) => size(part) + ' of ' + size(total);
    let restarting = false;
    let alive = true;
    let timer = 0;
    onDestroy(() => { alive = false; clearTimeout(timer); });
    onMount(() => { paint(); });

    async function paint() {
        const reply = await get<Stats>('/panel/stats');
        if (!alive) return;
        if (reply.ok && reply.data.ram) {
            stats = reply.data;
            if (reply.data.system) system = reply.data.system;
        } else if (!reply.ok && !restarting) say(reply.error);
        timer = window.setTimeout(paint, 3000);
    }

    async function restart() {
        if (!await sure('Restart RMLX?', 'Restart RMLX',
            'Running downloads stop. It comes back by itself only when started with run.cmd, run.sh or Docker.'))
            return;
        if (!alive || !told(await call('POST', '/panel/restart'))) return;
        restarting = true;
        say('Restarting…', true);
        for (let i = 0; i < 40; i++) {
            await new Promise((next) => setTimeout(next, 1500));
            if (!alive) return;
            const up = await fetch('/health', { cache: 'no-store' }).then((r) => r.ok, () => false);
            if (!alive) return;
            if (up && i > 1) { location.reload(); return; }
        }
        restarting = false;
        say('RMLX hasn’t come back. If its port changed, open the new address. Otherwise start it again.');
    }

    async function update() {
        const reply = await get<{ text: string; version?: string }>('/panel/update');
        if (!alive || !told(reply, reply.data?.text) || !reply.data.version) return;
        const next = reply.data.version;
        const yes = await sure('Install version ' + next + ' and restart?', 'Install and restart', reply.data.text);
        if (!yes || !alive) return;
        told(await call('POST', '/panel/update', { version: next }), 'Installed. Restarting…');
    }
</script>

<div class="grid grid-cols-[minmax(0,1fr)] gap-4">
    {#if boss}
        <div class="flex flex-wrap justify-end gap-2">
            {#if owner}<Button onclick={update}>Check for updates</Button>{/if}
            <Button look="risk" onclick={restart}>Restart RMLX</Button>
        </div>
    {/if}
    <div class="grid grid-cols-[repeat(auto-fit,minmax(min(16rem,100%),1fr))] gap-4">
        <Meter name="Memory" percent={stats?.ram ? used(stats.ram) : null} detail={stats?.ram ? of(stats.ram) : ''} />
        <Meter name="Disk" percent={stats ? used(stats.disk) : null} detail={stats ? of(stats.disk) : ''} />
        {#if system}<Meter name="Processor" percent={system.cpu} detail={system.cores + ' cores'} />{/if}
    </div>
    <dl class="grid grid-cols-[repeat(auto-fit,minmax(min(8.5rem,100%),1fr))] gap-x-8 gap-y-4 rounded-card border border-line bg-card p-5">
        {#each facts as [name, value] (name)}
            <div class="min-w-0">
                <dt class="text-[0.8125rem] text-muted">{name}</dt>
                <dd class="mt-0.5 font-semibold whitespace-pre-wrap tabular-nums wrap-anywhere">{value}</dd>
            </div>
        {/each}
    </dl>
    {#if system}
        <div class="grid grid-cols-[repeat(auto-fit,minmax(min(24rem,100%),1fr))] items-start gap-4">
            {#if missing.length}
                <Card class="border-warn/35!">
                    <h2 class="text-warn">Missing tools</h2>
                    <Rows>
                        {#each missing as [part, tools] (part)}<Row name={part} info={'Needs ' + tools.join(', ')} />{/each}
                    </Rows>
                </Card>
            {/if}
            <Card title="Busiest programs">
                <table class="w-full table-fixed text-sm tabular-nums">
                    <thead>
                        <tr class="border-b border-line text-xs text-muted">
                            <th scope="col" class="w-[55%] pb-2 text-left font-normal">Program</th>
                            <th scope="col" class="pb-2 text-right font-normal">Processor</th>
                            <th scope="col" class="pb-2 text-right font-normal">Memory</th>
                        </tr>
                    </thead>
                    <tbody class="divide-y divide-line">
                        {#each system.top as program, i (i)}
                            <tr>
                                <td class="py-2 wrap-anywhere">{program.name}</td>
                                <td class="py-2 text-right">{program.cpu.toFixed(1)}%</td>
                                <td class="py-2 text-right">{program.mem.toFixed(1)}%</td>
                            </tr>
                        {:else}
                            <tr><td colspan="3" class="py-2 text-muted">Nothing is busy.</td></tr>
                        {/each}
                    </tbody>
                </table>
            </Card>
        </div>
    {/if}
    {#if boss}<Log />{/if}
    {#if owner}<Audit />{/if}
</div>
