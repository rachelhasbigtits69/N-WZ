<!-- Who did what, for the owner, fetched only when asked for. `show` reads the entries. -->
<script lang="ts">
    import { onDestroy } from 'svelte';
    import { get } from '#lib/api.ts';
    import { told } from '#lib/state.svelte.ts';
    import { Button, Card, None, Row, Rows } from '#lib/ui/index.ts';

    interface Entry { action: string; target?: string | null; time: number; actor: number; result: string }

    let entries = $state<Entry[] | null>(null);
    let alive = true;
    onDestroy(() => { alive = false; });

    async function show() {
        const reply = await get<Entry[]>('/panel/audit');
        if (alive && told(reply)) entries = reply.data;
    }
</script>

<Card class="grid-cols-[minmax(0,1fr)]">
    <div class="flex flex-wrap items-center justify-between gap-3">
        <h2>Who did what</h2>
        <Button small onclick={show}>Show entries</Button>
    </div>
    <div aria-live="polite" class="empty:hidden">
        {#if entries?.length}
            <Rows>
                {#each entries as entry, i (i)}
                    <Row name={entry.action + (entry.target ? ' ' + entry.target : '')}
                        info={new Date(entry.time).toLocaleString() + ' · user ' + entry.actor + ' · ' + entry.result} />
                {/each}
            </Rows>
        {:else if entries}
            <None text="Nothing recorded yet." />
        {/if}
    </div>
</Card>
