<!-- One line of a settings list: the name with its badges, what it does, its key with Reset beside it, and the
     control on the right, below the text where there is little room. `fit`: a control only as wide as it needs; a
     `switch` always stays on the right. -->
<script lang="ts">
    import type { Snippet } from 'svelte';
    import { Badge } from '#lib/ui/index.ts';

    interface Props {
        name: string; info?: string; about?: string; key?: string; marks?: string[]; fit?: 'switch' | 'buttons'; hidden?: boolean;
        onreset?: (() => unknown) | false; item?: HTMLElement; children: Snippet;
    }
    let {
        name, info = '', about, key = name, marks = [], fit, hidden = false, onreset, item = $bindable(), children,
    }: Props = $props();
</script>

<li
    bind:this={item} {hidden}
    class={[
        '-mt-px grid gap-x-10 gap-y-3 border-t border-line px-4 py-4 [&[hidden]]:hidden sm:px-5',
        fit === 'switch' && 'grid-cols-[minmax(0,1fr)_auto] items-center',
        fit === 'buttons' && '@lg:grid-cols-[minmax(0,1fr)_auto] @lg:items-center',
        !fit && 'items-start @2xl:grid-cols-[minmax(0,1fr)_minmax(0,20rem)] @5xl:grid-cols-[minmax(0,1fr)_minmax(0,24rem)]',
    ]}
>
    <div class="min-w-0">
        <div class="flex flex-wrap items-center gap-x-2.5 gap-y-1">
            <b class="wrap-anywhere">{name}</b>
            {#each marks as text (text)}<Badge {text} />{/each}
        </div>
        {#if info}<p id={about} class="mt-0.5 max-w-[44rem] text-[0.8125rem] text-muted wrap-anywhere">{info}</p>{/if}
        {#if key !== name || onreset}
            <div class="mt-1 flex flex-wrap items-center gap-x-3 text-xs text-faint">
                {#if key !== name}<span class="wrap-anywhere">{key}</span>{/if}
                {#if onreset}
                    <button type="button" aria-label="Reset {key}" onclick={onreset} class="min-h-6 text-muted underline underline-offset-3 hover:text-text">Reset</button>
                {/if}
            </div>
        {/if}
    </div>
    {@render children()}
</li>
