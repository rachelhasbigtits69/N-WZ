<!-- Around every page: the styles, the passing note and the yes or no question of `sure`. -->
<script lang="ts">
    import '../app.css';
    import type { Snippet } from 'svelte';
    import { app } from '#lib/state.svelte.ts';
    import { Button, Dialog } from '#lib/ui/index.ts';

    let { children }: { children: Snippet } = $props();
    function answer(yes: boolean) {
        app.question?.answer(yes);
        app.question = null;
    }
</script>

{@render children()}
<div role="status" class="pointer-events-none fixed right-6 bottom-6 z-50 max-w-[min(26rem,calc(100vw-2rem))]">
    {#if app.note}
        <p class={['pointer-events-auto rounded-field border border-l-3 border-line-strong bg-float px-4.5 py-3 text-sm shadow-float wrap-anywhere', app.note.good ? 'border-l-good' : 'border-l-bad']}>{app.note.text}</p>
    {/if}
</div>
{#if app.question}
    <Dialog open title={app.question.title} about={app.question.about} onclose={() => answer(false)}>
        {#snippet acts()}
            <Button look="quiet" onclick={() => answer(false)}>Go back</Button>
            <Button look="main" onclick={() => answer(true)}>{app.question?.yes}</Button>
        {/snippet}
    </Dialog>
{/if}
