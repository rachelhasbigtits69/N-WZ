<!-- One listing: the path (Top, Results, the folders), how many entries, and a row for each with Download and More for
     Count and Delete. The top level itself offers no actions. -->
<script lang="ts">
    import FileIcon from '@lucide/svelte/icons/file';
    import Folder from '@lucide/svelte/icons/folder';
    import { start } from '#lib/state.svelte.ts';
    import { Button, Menu, None, Rows } from '#lib/ui/index.ts';
    import { size } from '#lib/words.ts';
    import type { Entry, Step } from './types.ts';

    interface Props {
        list: Entry[]; trail: Step[]; searched: boolean;
        top: () => unknown; results: () => unknown; browse: (next: Step[]) => unknown;
        count: (entry: Entry) => unknown; drop: (entry: Entry) => unknown;
    }
    let { list, trail, searched, top, results, browse, count, drop }: Props = $props();
    const root = $derived(!searched && !trail.length);
    const crumbs = $derived([
        { name: 'Top', run: top, here: root },
        ...(searched ? [{ name: 'Results', run: results, here: !trail.length }] : []),
        ...trail.map(([name], depth) => ({
            name, run: () => browse(trail.slice(0, depth + 1)), here: depth === trail.length - 1,
        })),
    ]);
</script>

<div class="mb-3 flex flex-wrap items-center justify-between gap-3">
    <nav aria-label="Path" class="min-w-0">
        <ol class="flex flex-wrap items-center">
            {#each crumbs as crumb, i (i)}
                <li class="flex min-w-0 items-center">
                    {#if i}<span aria-hidden="true" class="px-0.5 text-faint">/</span>{/if}
                    <button type="button" aria-current={crumb.here ? 'location' : undefined} onclick={() => crumb.run()} class="min-h-9 rounded-field px-2 text-left text-sm text-muted transition-colors wrap-anywhere hover:bg-hover hover:text-text aria-[current]:font-semibold aria-[current]:text-text">{crumb.name}</button>
                </li>
            {/each}
        </ol>
    </nav>
    <p role="status" class="text-[0.8125rem] text-muted">{list.length + (list.length === 1 ? ' entry' : ' entries')}</p>
</div>
{#if !list.length}
    <None text="Nothing here." />
{:else}
    <Rows>
        {#each list as entry, i (i)}
            <li class="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-3 px-3 py-1.5 sm:grid-cols-[minmax(0,1fr)_6rem_9.5rem]">
                {#if entry.folder}
                    <button type="button" aria-label="Open folder {entry.name}" onclick={() => browse([...trail, [entry.name, entry.id]])} class="flex min-h-11 min-w-0 items-center gap-3 rounded-field px-2 text-left max-sm:col-span-2 font-semibold transition-colors hover:bg-hover">
                        <Folder class="size-4.5 shrink-0 text-muted" aria-hidden="true" /><span class="min-w-0 wrap-anywhere">{entry.name}</span>
                    </button>
                {:else}
                    <span class="flex min-h-11 min-w-0 items-center gap-3 px-2 max-sm:col-span-2">
                        <FileIcon class="size-4.5 shrink-0 text-faint" aria-hidden="true" /><span class="min-w-0 wrap-anywhere">{entry.name}</span>
                    </span>
                {/if}
                <span class="text-[0.8125rem] text-muted tabular-nums max-sm:pl-9.5 sm:text-right">{entry.size ? size(entry.size) : entry.folder ? 'Folder' : ''}</span>
                <div class="flex items-center justify-end gap-2">
                    {#if !root}
                        <Button small look="quiet" aria-label="Download {entry.name}" onclick={() => start(entry.id, 'pc', entry.name)}>Download</Button>
                        <Menu about={entry.name} acts={[
                            { label: 'Count', run: () => count(entry) },
                            { label: 'Delete', run: () => drop(entry), risk: true },
                        ]} />
                    {/if}
                </div>
            </li>
        {/each}
    </Rows>
{/if}
