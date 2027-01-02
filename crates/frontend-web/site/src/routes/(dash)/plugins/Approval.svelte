<!-- What a plugin asks to be allowed, before it is turned on. `show` opens it; `allow` approves, then turns it on, and
     keeps the server's error inside the dialog. -->
<script lang="ts">
    import { onDestroy } from 'svelte';
    import type { Reply } from '#lib/api.ts';
    import { Button, Dialog, None, Row, Rows } from '#lib/ui/index.ts';
    import type { Card } from './types.ts';

    interface Props { act: (name: string, action: string) => Promise<Reply<unknown>>; again: (text: string) => Promise<unknown>; closed: () => void }
    let { act, again, closed }: Props = $props();
    let open = $state(false);
    let card = $state<Card | null>(null);
    let news = $state('');
    let wrong = $state('');
    let opened = $state(0);
    let alive = true;
    onDestroy(() => { alive = false; });

    $effect(() => (open ? () => { setTimeout(closed, 50); } : undefined));

    export function show(next: Card, note = '') {
        opened++;
        card = next;
        news = note;
        wrong = '';
        open = true;
    }

    async function allow(name: string) {
        const own = opened;
        for (const action of ['approve', 'enable']) {
            const done = await act(name, action);
            if (!alive) return;
            if (own === opened) {
                news = '';
                wrong = done.ok ? '' : done.error;
            }
            if (!done.ok) return;
        }
        if (own === opened) open = false;
        await again(name + ' is on after a restart.');
    }
</script>

{#if card}
    <Dialog bind:open title="{card.name} {card.version} asks for">
        {#if card.asks.length}
            <Rows>
                {#each card.asks as ask, i (i)}
                    <Row name={ask.words} info={ask.permission + (ask.granted ? ' · already allowed' : '')} />
                {/each}
            </Rows>
        {:else}
            <None text="No permissions." />
        {/if}
        <p role="status" class={['text-sm wrap-anywhere empty:hidden', wrong ? 'text-bad' : 'text-good']}>{wrong || news}</p>
        {#snippet acts()}
            <Button look="quiet" onclick={() => { open = false; }}>Go back</Button>
            {#key opened}<Button look="main" onclick={() => allow(card!.name)}>Allow and turn on</Button>{/key}
        {/snippet}
    </Dialog>
{/if}
