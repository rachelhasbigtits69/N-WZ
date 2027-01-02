<!-- A drop-down list drawn by the site, the same in every browser. `options`: value and label pairs, greyed out when
     `disabled`, those with the same `part` under one heading; `value` binds; `onchange` hears a choice. The label sits above it unless `quiet`. -->
<script lang="ts">
    import { Select } from 'bits-ui';
    import Check from '@lucide/svelte/icons/check';
    import Down from '@lucide/svelte/icons/chevron-down';

    interface Props {
        label: string; options: { value: string; label: string; disabled?: boolean; part?: string }[]; value?: string; quiet?: boolean; disabled?: boolean;
        name?: string; onchange?: (value: string) => unknown; class?: string;
    }
    let { label, options, value = $bindable(''), quiet = false, disabled = false, name, onchange, class: extra = '' }: Props = $props();
    const id = $props.id();
    const chosen = $derived(options.find((option) => option.value === value)?.label ?? '');
</script>

<div class={['grid gap-1.5 text-[0.8125rem] text-muted', extra]}>
    <span id="{id}-label" class={quiet ? 'sr-only' : ''}>{label}</span>
    <Select.Root type="single" bind:value items={options} {disabled} {name} onValueChange={(now) => onchange?.(now)}>
        <Select.Trigger
            aria-labelledby="{id}-label {id}-chosen"
            class="flex min-h-10.5 w-full min-w-0 items-center justify-between gap-2 rounded-field border border-line-strong bg-field px-3.5 text-left text-[0.9375rem] text-text transition-colors hover:border-line-hover data-[state=open]:border-accent disabled:opacity-55"
        >
            <span id="{id}-chosen" class="truncate">{chosen || 'Choose'}</span>
            <Down class="size-4 shrink-0 text-muted" aria-hidden="true" />
        </Select.Trigger>
        <Select.Portal>
            <Select.Content sideOffset={6} class="z-50 max-h-80 w-(--bits-select-anchor-width) min-w-40 overflow-y-auto rounded-field border border-line-strong bg-float p-1.5 text-text shadow-float outline-none">
                {#each options as option, at (option.value)}
                    {#if option.part && option.part !== options[at - 1]?.part}<p class="px-3 pt-3 pb-1 text-xs font-semibold text-accent-text">{option.part}</p>{/if}
                    <Select.Item
                        value={option.value} label={option.label} disabled={option.disabled}
                        class="flex min-h-9 cursor-pointer items-center justify-between gap-3 rounded-[7px] px-3 py-1.5 text-sm outline-none select-none data-disabled:cursor-default data-disabled:opacity-50 data-highlighted:bg-hover data-[selected]:font-semibold data-[selected]:text-accent-text"
                    >
                        {#snippet children({ selected })}
                            <span class="min-w-0 break-words">{option.label}</span>
                            {#if selected}<Check class="size-4 shrink-0" aria-hidden="true" />{/if}
                        {/snippet}
                    </Select.Item>
                {/each}
            </Select.Content>
        </Select.Portal>
    </Select.Root>
</div>
