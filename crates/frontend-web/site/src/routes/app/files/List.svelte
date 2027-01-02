<!-- The entries of one folder. Only the rows near the screen are drawn, so a folder may hold thousands. A press on a
     row's tick box or empty space goes to `pick`, a folder's name or arrow to `open`, Rename to `rename`. -->
<script lang="ts">
    import { on } from 'svelte/events';
    import Chevron from '@lucide/svelte/icons/chevron-right';
    import File from '@lucide/svelte/icons/file';
    import Folder from '@lucide/svelte/icons/folder';
    import { Bar, Tick } from '#lib/ui/index.ts';
    import { size } from '#lib/words.ts';
    import type { Entry, Sums } from './tree.ts';

    interface Props {
        entries: Entry[]; sums: Sums; edit: boolean;
        pick: (entry: Entry, range: boolean) => void; open: (entry: Entry) => void; rename: (entry: Entry) => void;
    }
    let { entries, sums, edit, pick, open, rename }: Props = $props();
    const SPARE = 10;
    let scroll = $state(scrollY), tall = $state(innerHeight), wide = $state(innerWidth);
    const high = $derived(wide < 640 ? 80 : 58);
    const first = $derived(Math.max(0, Math.min(Math.floor(scroll / high) - SPARE, entries.length - 1)));
    const drawn = $derived(entries.slice(first, first + Math.ceil(tall / high) + 2 * SPARE).map((entry) => {
        const { files = 0, bytes = 0, chosen = 0 } = sums.get(entry) ?? {};
        const all = chosen === files;
        const done = entry.progress === undefined ? null : Math.min(100, Math.max(0, Math.round(entry.progress)));
        return { entry, folder: entry.type === 'folder', name: entry.name, files, bytes, all, some: chosen > 0 && !all, done };
    }));
    const press = (entry: Entry) => (row: HTMLElement) => on(row, 'click', (event) => {
        if (!(event.target as Element).closest('[data-own]')) pick(entry, event.shiftKey);
    });
</script>

<svelte:window onscroll={() => { scroll = scrollY; }} onresize={() => { tall = innerHeight; wide = innerWidth; }} />

{#snippet facts(files: number, bytes: number, folder: boolean)}
    <span class="sm:hidden">{size(bytes)}</span>
    {#if folder}<span class="max-sm:before:mr-2 max-sm:before:content-['·']">{files} file{files === 1 ? '' : 's'}</span>{/if}
{/snippet}

<ul aria-label="Files" class="overflow-hidden rounded-b-card" style:height="{entries.length * high}px" style:padding-top="{first * high}px">
    {#each drawn as { entry, folder, name, files, bytes, all, some, done }, at (entry.id)}
        <li
            aria-setsize={entries.length} aria-posinset={first + at + 1} style:height="{high}px" {@attach press(entry)}
            class={['flex cursor-pointer items-center gap-3 px-4 transition-colors select-none hover:bg-tint sm:gap-3.5 sm:px-5', first + at > 0 && 'border-t border-line']}
        >
            <Tick label={name} checked={all} {some} quiet />
            <span class={['max-sm:hidden', folder ? 'text-muted' : 'text-faint']}>
                {#if folder}<Folder class="size-4.5" strokeWidth={1.7} aria-hidden="true" />{:else}<File class="size-4.5" strokeWidth={1.7} aria-hidden="true" />{/if}
            </span>
            {#if folder}
                <button type="button" data-own title={name} onclick={() => open(entry)} class="group flex h-full min-w-0 flex-1 items-center gap-3 rounded-field text-left -outline-offset-2">
                    <span class="grid min-w-0 flex-1">
                        <span class="line-clamp-2 text-sm leading-snug font-semibold break-all group-hover:underline sm:line-clamp-1">{name}</span>
                        <span class="flex gap-2 text-xs text-muted">{@render facts(files, bytes, true)}</span>
                    </span>
                    <span class="text-[0.8125rem] whitespace-nowrap text-muted tabular-nums max-sm:hidden">{size(bytes)}</span>
                    <Chevron class="size-4 shrink-0 text-muted" aria-hidden="true" />
                </button>
            {:else}
                <div class="grid min-w-0 flex-1">
                    <span title={name} class="line-clamp-2 text-sm leading-snug break-all sm:line-clamp-1">{name}</span>
                    <span class="flex items-center gap-2.5 text-xs text-muted empty:hidden">
                        {@render facts(files, bytes, false)}
                        {#if done !== null && done < 100}
                            <span class="w-16"><Bar value={done / 100} label="Progress of {name}" /></span>{done}%
                        {:else if done !== null}<span class="text-good">Complete</span>{/if}
                        {#if edit}<button type="button" data-own aria-label="Rename {name}" onclick={() => rename(entry)} class="rounded-sm py-0.5 underline decoration-line-hover underline-offset-3 transition-colors hover:text-text">Rename</button>{/if}
                    </span>
                </div>
                <span class="text-[0.8125rem] whitespace-nowrap text-muted tabular-nums max-sm:hidden sm:mr-7">{size(bytes)}</span>
            {/if}
        </li>
    {/each}
</ul>
