<!-- The AI page: a question, the card that asks before the AI acts, and the answer. `send`: a request that goes to the
     sign-in page when the session ended; `post`: JSON with the CSRF token; `wait`: polls a turn and stops at each card
     for Yes or No; `ask`: starts a turn. Leaving the page ends its requests. -->
<script lang="ts">
    import { onDestroy, tick } from 'svelte';
    import { values } from '#lib/api.ts';
    import { Button, Card, Field } from '#lib/ui/index.ts';
    import Working from '../tasks/Working.svelte';

    interface Turn { status: 'running' | 'confirm' | 'done'; id: number; text?: string; diff?: string | null }

    const token = values<{ csrf?: string }>('/ai');
    const leave = new AbortController();
    onDestroy(() => leave.abort());
    let question = $state('');
    let said = $state('');
    let busy = $state(false);
    let card = $state.raw<{ text: string; diff: string; answer: (yes: boolean) => void } | null>(null);
    let log = $state<HTMLElement>();
    let seen: number | null = null;

    async function send(url: string, init: RequestInit = {}): Promise<Response> {
        const reply = await fetch(url, { credentials: 'same-origin', signal: leave.signal, ...init });
        if (reply.status === 401) location.href = '/login';
        return reply;
    }

    const post = async (url: string, body: unknown) => send(url, {
        method: 'POST', headers: { 'Content-Type': 'application/json', 'X-CSRF-Token': (await token).csrf ?? '' },
        body: JSON.stringify(body),
    });

    async function wait(id: number): Promise<void> {
        for (;;) {
            const reply = await send('/ai/turn/' + id + (seen === null ? '' : '?seen=' + seen));
            if (!reply.ok) { said = 'The answer was lost.'; return; }
            const turn = await reply.json() as Turn;
            if (turn.status === 'confirm') {
                const confirmed = await new Promise<boolean>((answer) => {
                    card = { text: turn.text ?? '', diff: turn.diff ?? '', answer };
                });
                card = null;
                await tick();
                log?.focus();
                await post('/ai/confirm/' + turn.id, { confirmed });
                seen = turn.id;
            } else if (turn.status === 'done') { said = turn.text ?? ''; return; }
        }
    }

    async function ask(event: SubmitEvent) {
        event.preventDefault();
        const text = question.trim();
        if (!text || busy) return;
        busy = true;
        try {
            const reply = await post('/ai/turn', { text, quoted: null });
            if (reply.status === 409) said = 'One request at a time.';
            else if (!reply.ok) said = 'That didn’t work. Try again.';
            else await wait((await reply.json() as { id: number }).id);
        } catch {
            said = 'The AI can’t be reached right now.';
        } finally {
            busy = false;
            await tick();
            if (document.activeElement === document.body) event.submitter?.focus();
        }
    }
</script>

<div class="grid max-w-208 gap-5">
    <form onsubmit={ask}>
        <Card>
            <Field label="Your question" name="text" rows={5} maxlength={4000} required bind:value={question} />
            <Button type="submit" look="main" disabled={busy} class="min-w-28 justify-self-end">Ask</Button>
        </Card>
    </form>
    {#if card}
        {const { text, diff, answer } = $derived(card)}
        <div role="group" aria-labelledby="card-text" class="grid gap-4 rounded-card border border-accent bg-card p-5">
            <p id="card-text" role="alert" class="font-semibold whitespace-pre-wrap wrap-anywhere">{text}</p>
            {#if diff}<pre class="max-h-96 overflow-auto rounded-field border border-line bg-field px-3.5 py-3 text-[0.8125rem] leading-relaxed whitespace-pre-wrap wrap-anywhere">{diff}</pre>{/if}
            <div class="flex justify-end gap-2">
                <Button onclick={() => answer(false)}>No</Button>
                <Button look="main" onclick={() => answer(true)}>Yes</Button>
            </div>
        </div>
    {:else if busy}
        <Working label="Your question" />
    {/if}
    <div bind:this={log} tabindex="-1" aria-live="polite" aria-busy={busy} class="outline-none">
        {#if said}<p class="rounded-card border border-line bg-card p-5 whitespace-pre-wrap wrap-anywhere">{said}</p>{/if}
    </div>
</div>
