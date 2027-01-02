<!-- The downloads page: the add box, then the live task list with its total speed and, for those who manage the bot,
     everyone's tasks and Cancel all (`stop`). -->
<script lang="ts">
    import { onDestroy } from 'svelte';
    import { admin, say, sure } from '#lib/state.svelte.ts';
    import { Button, Flip, None, Rows } from '#lib/ui/index.ts';
    import { size } from '#lib/words.ts';
    import Add from './Add.svelte';
    import { act, Live } from './live.svelte.ts';
    import Task from './Task.svelte';

    const live = new Live();
    void live.load();
    live.open();
    onDestroy(() => live.close());

    const shown = $derived([...live.rows.values()].reverse());
    const sum = $derived.by(() => {
        const active = shown.filter((row) => !row.ended);
        const speed = active.reduce((total, row) => total + (row.task.speed || 0), 0);
        return active.length ? active.length + ' active' + (speed ? ' · ' + size(speed) + '/s' : '') : '';
    });

    async function stop() {
        if (!await sure('Cancel every download?', 'Cancel all', 'This also stops other people’s downloads.')) return;
        const reply = await act<{ cancelled: number }>('/tasks/cancel/all', {});
        if (reply.ok) say(reply.data.cancelled + ' cancelled.', true);
    }
</script>

<Add begun={(id) => live.begun(id)} sent={() => void live.load()} />
<div class="mb-3 flex min-h-9 flex-wrap items-center gap-x-5 gap-y-2">
    <div class="mr-auto flex flex-wrap items-baseline gap-x-3"><h2>Tasks</h2><p class="text-[0.8125rem] text-muted tabular-nums">{sum}</p></div>
    {#if admin()}
        <div class="flex items-center justify-between gap-5 max-sm:w-full">
            <Flip label="Show everyone’s" shown bind:checked={live.everyone} onchange={() => { live.rows.clear(); void live.load(); }} />
            <Button look="risk" small onclick={stop}>Cancel all</Button>
        </div>
    {/if}
</div>
{#if shown.length}
    <Rows>{#each shown as row (row.task.id)}<Task {row} prompt={live.prompts.findLast((one) => one.task === row.task.id)} />{/each}</Rows>
{:else}
    <None text="Nothing here yet. Paste a link above to start." />
{/if}
