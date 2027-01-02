<!-- A window over the page: `title`, an optional `about` line, its content, and `acts` for the buttons at the bottom.
     `open` binds; Escape and a press outside close it and call `onclose`. -->
<script lang="ts">
    import type { Snippet } from 'svelte';
    import { Dialog } from 'bits-ui';

    interface Props {
        open?: boolean; title: string; about?: string; wide?: boolean; onclose?: () => void; children?: Snippet; acts?: Snippet;
    }
    let { open = $bindable(false), title, about = '', wide = false, onclose, children, acts }: Props = $props();
</script>

<Dialog.Root bind:open onOpenChange={(now) => { if (!now) onclose?.(); }}>
    <Dialog.Portal>
        <Dialog.Overlay class="fixed inset-0 z-40 bg-scrim" />
        <Dialog.Content class={['fixed top-1/2 left-1/2 z-40 grid max-h-[calc(100dvh-2rem)] w-[calc(100vw-2rem)] -translate-1/2 gap-4 overflow-y-auto rounded-[18px] border border-line-strong bg-float p-6 text-text shadow-float outline-none', wide ? 'max-w-2xl' : 'max-w-md']}>
            <div class="grid gap-1.5">
                <Dialog.Title class="text-[1.0625rem] font-semibold wrap-anywhere">{title}</Dialog.Title>
                {#if about}<Dialog.Description class="text-sm text-muted wrap-anywhere">{about}</Dialog.Description>{/if}
            </div>
            {@render children?.()}
            {#if acts}<div class="flex flex-wrap justify-end gap-2">{@render acts()}</div>{/if}
        </Dialog.Content>
    </Dialog.Portal>
</Dialog.Root>
