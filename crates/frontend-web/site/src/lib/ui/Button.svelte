<!-- A button, or a link that looks like one when it has `href`. `look`: `main` for the one main action of a page, `quiet`,
     `risk` for what can't be undone. `onclick` may be async: the button waits, so it can't be pressed twice. -->
<script lang="ts">
    import type { Snippet } from 'svelte';
    import type { HTMLButtonAttributes } from 'svelte/elements';

    interface Props extends Omit<HTMLButtonAttributes, 'onclick'> {
        look?: 'plain' | 'main' | 'quiet' | 'risk'; small?: boolean; href?: string;
        onclick?: (event: MouseEvent) => unknown; children: Snippet;
    }
    let { look = 'plain', small = false, href, onclick, disabled, type = 'button', class: extra = '', children, ...rest }: Props = $props();
    let busy = $state(false);
    const LOOKS = {
        plain: 'border-line-strong bg-raised text-text hover:border-line-hover hover:bg-hover',
        main: 'border-transparent bg-accent text-on-accent hover:bg-accent-high',
        quiet: 'border-line-strong text-muted hover:bg-hover hover:text-text',
        risk: 'border-bad/30 text-bad hover:bg-bad/10',
    };
    const looks = $derived([
        'inline-flex items-center justify-center gap-2 rounded-field border font-semibold whitespace-nowrap transition-colors',
        'disabled:cursor-default disabled:opacity-50', LOOKS[look], small ? 'min-h-8.5 px-3 text-[0.8125rem]' : 'min-h-10 px-4.5 text-sm', extra,
    ]);
    async function press(event: MouseEvent) {
        if (!onclick) return;
        busy = true;
        try { await onclick(event); } finally { busy = false; }
    }
</script>

{#if href}
    <a {href} class={looks} {...rest as object}>{@render children()}</a>
{:else}
    <button {type} disabled={disabled || busy} class={looks} onclick={press} {...rest}>{@render children()}</button>
{/if}
