<!-- An on and off switch for a setting that acts at once. `label` names it for screen readers, or beside it with `shown`. -->
<script lang="ts">
    import { Switch } from 'bits-ui';

    interface Props { label: string; checked?: boolean; shown?: boolean; disabled?: boolean; onchange?: (on: boolean) => unknown }
    let { label, checked = $bindable(false), shown = false, disabled = false, onchange }: Props = $props();
    const id = $props.id();
</script>

<span class="inline-flex items-center gap-2.5 text-sm text-text">
    <Switch.Root
        {id} bind:checked {disabled} aria-label={shown ? undefined : label} onCheckedChange={(on) => onchange?.(on)}
        class="inline-flex h-[1.45rem] w-10 shrink-0 items-center rounded-full bg-off px-[3px] transition-colors data-[state=checked]:bg-accent disabled:opacity-50"
    >
        <Switch.Thumb class="size-4 rounded-full bg-knob shadow-sm transition-transform data-[state=checked]:translate-x-[1.1rem] data-[state=checked]:bg-[#FFF]" />
    </Switch.Root>
    {#if shown}<label for={id}>{label}</label>{/if}
</span>
