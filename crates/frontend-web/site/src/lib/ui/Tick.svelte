<!-- A check box with its label. `some` shows the dash of a partly chosen folder; `quiet` hides the label from sight. -->
<script lang="ts">
    import { Checkbox } from 'bits-ui';
    import Check from '@lucide/svelte/icons/check';
    import Minus from '@lucide/svelte/icons/minus';

    interface Props {
        label: string; checked?: boolean; some?: boolean; quiet?: boolean; disabled?: boolean; name?: string;
        onchange?: (checked: boolean) => unknown;
    }
    let { label, checked = $bindable(false), some = false, quiet = false, disabled = false, name, onchange }: Props = $props();
    const id = $props.id();
</script>

<span class="inline-flex items-center gap-2.5 text-sm text-text">
    <Checkbox.Root
        {id} bind:checked indeterminate={some} {disabled} {name} aria-label={quiet ? label : undefined} onCheckedChange={(now) => onchange?.(now)}
        class="grid size-[1.2rem] shrink-0 place-items-center rounded-md border border-line-hover bg-field text-on-accent transition-colors hover:border-accent disabled:opacity-50 data-[state=checked]:border-accent data-[state=checked]:bg-accent data-[state=indeterminate]:border-accent data-[state=indeterminate]:bg-accent"
    >
        {#snippet children({ checked, indeterminate })}
            {#if indeterminate}<Minus class="size-3.5" strokeWidth={3} />{:else if checked}<Check class="size-3.5" strokeWidth={3} />{/if}
        {/snippet}
    </Checkbox.Root>
    {#if !quiet}<label for={id}>{label}</label>{/if}
</span>
