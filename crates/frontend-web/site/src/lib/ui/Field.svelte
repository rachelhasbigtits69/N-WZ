<!-- A text field, or a text area with `rows`, under its label. `hint` explains it below; `quiet` hides the label from
     sight but not from screen readers. -->
<script lang="ts">
    import type { HTMLInputAttributes } from 'svelte/elements';

    interface Props extends Omit<HTMLInputAttributes, 'value'> {
        label: string; value?: string | number | null; hint?: string; rows?: number; quiet?: boolean;
    }
    let { label, value = $bindable(''), hint = '', rows, quiet = false, class: extra = '', ...rest }: Props = $props();
    const looks = 'w-full min-w-0 rounded-field border border-line-strong bg-field px-3.5 py-2 text-[0.9375rem] text-text transition-colors '
        + 'hover:border-line-hover focus:border-accent focus:outline-3 focus:outline-offset-0 focus:outline-accent/20 disabled:opacity-55';
</script>

<label class={['grid gap-1.5 text-[0.8125rem] text-muted', extra]}>
    <span class={quiet ? 'sr-only' : ''}>{label}</span>
    {#if rows}
        <textarea bind:value {rows} class={[looks, 'resize-y leading-normal']} {...rest as object}></textarea>
    {:else}
        <input bind:value class={[looks, 'min-h-10.5']} {...rest} />
    {/if}
    {#if hint}<span class="text-xs text-faint">{hint}</span>{/if}
</label>
