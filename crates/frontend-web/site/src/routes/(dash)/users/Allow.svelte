<!-- The form that allows or blocks an id. `send` hands it to `change` and, once that worked, empties the fields. -->
<script lang="ts">
    import { Button, Card, Field, Select } from '#lib/ui/index.ts';

    let { change }: { change: (action: string, telegram: number, more: { minutes: number | null }, text: string) => Promise<boolean> } = $props();
    let id = $state('');
    let action = $state('allow');
    let minutes = $state<number | null>(null);
    let busy = $state(false);
    const OPTIONS = [
        { value: 'allow', label: 'Allow the bot' },
        { value: 'allow_web', label: 'Allow the bot and this website' },
        { value: 'block', label: 'Block' },
    ];

    async function send(event: SubmitEvent) {
        event.preventDefault();
        busy = true;
        const more = { minutes: action === 'block' && minutes ? Number(minutes) : null };
        const done = await change(action, Number(id), more, 'Saved.');
        busy = false;
        if (!done) return;
        id = '';
        action = 'allow';
        minutes = null;
    }
</script>

<Card title="Allow or block" class="max-lg:order-first lg:sticky lg:top-6">
    <form onsubmit={send} class="grid gap-3.5">
        <Field label="Telegram id" hint="Groups start with -100." pattern={'-?[0-9]{1,15}'} required autocomplete="off" bind:value={id} />
        <Select label="What to do" options={OPTIONS} bind:value={action} />
        {#if action === 'block'}
            <Field label="Block for how many minutes" type="number" min="1" max="5256000" placeholder="Empty: for good" bind:value={minutes} />
        {/if}
        <Button look="main" type="submit" disabled={busy}>Save</Button>
    </form>
</Card>
