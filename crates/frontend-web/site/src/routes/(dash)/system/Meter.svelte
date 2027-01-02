<!-- One share of something in use: its name, percentage, bar and a line of detail. `percent` is null until known. -->
<script lang="ts">
    import { Bar, Card } from '#lib/ui/index.ts';

    let { name, percent, detail }: { name: string; percent: number | null; detail: string } = $props();
</script>

<Card class="content-start gap-2.5!">
    <h2 class="text-[0.8125rem]! font-normal! text-muted">{name}</h2>
    <b class="text-4xl leading-tight tracking-tight tabular-nums">{percent === null ? '–' : percent.toFixed(0) + '%'}</b>
    <Bar label={name} value={(percent ?? 0) / 100} />
    <p class="min-h-5 text-[0.8125rem] text-muted wrap-anywhere">{detail}</p>
</Card>
