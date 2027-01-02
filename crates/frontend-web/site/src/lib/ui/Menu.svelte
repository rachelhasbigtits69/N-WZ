<!-- A More button with a small menu, for what a row can do besides its one or two common actions. `about` names the row;
     each act has a label, a `run`, and `risk` when it can't be undone; false ones are left out. While one runs, none
     can start. -->
<script lang="ts">
    import { DropdownMenu } from 'bits-ui';
    import More from '@lucide/svelte/icons/ellipsis';

    interface Act { label: string; run: () => unknown; risk?: boolean }
    let { about, acts }: { about: string; acts: (Act | false | null | undefined)[] } = $props();
    let busy = $state(false);
    const shown = $derived(acts.filter((act): act is Act => Boolean(act)));
    async function run(act: Act) {
        busy = true;
        try { await act.run(); } finally { busy = false; }
    }
</script>

{#if shown.length}
    <DropdownMenu.Root>
        <DropdownMenu.Trigger aria-label="More for {about}" class="grid size-8.5 place-items-center rounded-field border border-line-strong text-muted transition-colors hover:bg-hover hover:text-text data-[state=open]:bg-hover">
            <More class="size-4" aria-hidden="true" />
        </DropdownMenu.Trigger>
        <DropdownMenu.Portal>
            <DropdownMenu.Content align="end" sideOffset={6} class="z-50 grid min-w-44 rounded-field border border-line-strong bg-float p-1.5 text-text shadow-float outline-none">
                {#each shown as act (act.label)}
                    <DropdownMenu.Item disabled={busy} onSelect={() => run(act)} class={['flex min-h-9 cursor-pointer items-center rounded-[7px] px-3 text-sm outline-none select-none data-disabled:cursor-default data-disabled:opacity-50 data-highlighted:bg-hover', act.risk && 'text-bad']}>{act.label}</DropdownMenu.Item>
                {/each}
            </DropdownMenu.Content>
        </DropdownMenu.Portal>
    </DropdownMenu.Root>
{/if}
