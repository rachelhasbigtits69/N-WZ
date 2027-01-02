<!-- The dashboard: the left panel with its links (`PAGES`; `sudo` ones only for who manages the bot,
     `ai` only when it is on), the page's title
     with the theme button, and the page. On a small screen the panel slides in from the menu button. -->
<script lang="ts">
    import type { Component, Snippet } from 'svelte';
    import { afterNavigate } from '$app/navigation';
    import { page } from '$app/state';
    import Bot from '@lucide/svelte/icons/bot';
    import Cloud from '@lucide/svelte/icons/cloud';
    import Down from '@lucide/svelte/icons/arrow-down-to-line';
    import Feeds from '@lucide/svelte/icons/rss';
    import Leave from '@lucide/svelte/icons/log-out';
    import Lines from '@lucide/svelte/icons/menu';
    import Mine from '@lucide/svelte/icons/sliders-horizontal';
    import Plug from '@lucide/svelte/icons/plug';
    import Search from '@lucide/svelte/icons/search';
    import Server from '@lucide/svelte/icons/server';
    import Sparkles from '@lucide/svelte/icons/sparkles';
    import User from '@lucide/svelte/icons/user-round';
    import Users from '@lucide/svelte/icons/users-round';
    import { token } from '#lib/api.ts';
    import { admin, app, meet, say } from '#lib/state.svelte.ts';
    import { Theme } from '#lib/ui/index.ts';

    interface Link { at: string; name: string; icon: Component; sudo?: boolean; ai?: boolean }
    const PAGES: [string, Link[]][] = [
        ['Library', [
            { at: '/tasks', name: 'Downloads', icon: Down }, { at: '/search', name: 'Search', icon: Search },
            { at: '/cloud', name: 'Cloud', icon: Cloud }, { at: '/feeds', name: 'Feeds', icon: Feeds },
        ]],
        ['Settings', [
            { at: '/settings', name: 'My settings', icon: Mine }, { at: '/bot', name: 'Bot settings', icon: Bot, sudo: true },
        ]],
        ['Manage', [
            { at: '/users', name: 'Users', icon: Users, sudo: true }, { at: '/plugins', name: 'Plugins', icon: Plug, sudo: true },
            { at: '/system', name: 'System', icon: Server }, { at: '/account', name: 'Account', icon: User },
            { at: '/ai', name: 'Ask the AI', icon: Sparkles, ai: true },
        ]],
    ];
    let { children }: { children: Snippet } = $props();
    let open = $state(false);
    let title = $state<HTMLElement>();
    const here = (at: string) => page.url.pathname === at || page.url.pathname.startsWith(at + '/');
    const name = $derived(PAGES.flatMap(([, links]) => links).find((link) => here(link.at))?.name ?? 'RMLX');
    meet();
    afterNavigate(({ type }) => {
        open = false;
        if (type === 'enter') return;
        say();
        title?.focus();
    });
</script>

<svelte:head><title>{name} · RMLX</title></svelte:head>
<svelte:window onkeydown={(event) => { if (event.key === 'Escape') open = false; }} />

<button type="button" aria-label="Menu" aria-expanded={open} aria-controls="side" onclick={() => { open = !open; }} class="fixed top-3 left-3 z-20 grid size-11 place-items-center rounded-field border border-line-strong bg-card lg:hidden"><Lines class="size-5" aria-hidden="true" /></button>
{#if open}<button type="button" tabindex="-1" aria-label="Close the menu" onclick={() => { open = false; }} class="fixed inset-0 z-25 bg-scrim lg:hidden"></button>{/if}
<aside id="side" class={['fixed inset-y-0 left-0 z-30 flex w-64 flex-col overflow-y-auto border-r border-line bg-side px-3.5 pt-5 pb-4 transition-[translate,visibility] lg:visible lg:translate-x-0', !open && 'invisible -translate-x-full']}>
    <a href="/tasks" class="flex items-center gap-3 px-2.5 text-lg font-bold"><img src="/assets/logo.svg" alt="" width="36" height="36" />RMLX</a>
    <nav aria-label="Pages" class="mt-4 grid gap-0.5">
        {#each PAGES as [group, links] (group)}
            <p class="mx-3 mt-4 mb-1.5 text-xs text-faint">{group}</p>
            {#each links as link (link.at)}
                {#if (!link.sudo || admin()) && (!link.ai || app.who.ai)}
                    <a href={link.at} aria-current={here(link.at) ? 'page' : undefined} class="group flex min-h-10 items-center gap-3 rounded-field px-3 text-muted transition-colors hover:bg-tint hover:text-text aria-[current]:bg-accent-soft aria-[current]:font-semibold aria-[current]:text-text">
                        <link.icon class="size-4.5 shrink-0 group-aria-[current]:text-accent-text" strokeWidth={1.7} aria-hidden="true" />{link.name}
                    </a>
                {/if}
            {/each}
        {/each}
    </nav>
    <div class="mt-auto pt-6">
        <form method="post" action="/logout" onsubmit={(event) => { event.currentTarget.csrf.value = token(); }}>
            <input type="hidden" name="csrf" />
            <button class="flex min-h-10 w-full items-center gap-3 rounded-field px-3 text-muted transition-colors hover:bg-tint hover:text-text"><Leave class="size-4.5 shrink-0" strokeWidth={1.7} aria-hidden="true" />Sign out</button>
        </form>
        <p class="mt-3 flex items-center gap-2 border-t border-line px-3 pt-4 text-xs text-faint">
            <i class={['size-1.75 shrink-0 rounded-full', app.who.telegram ? 'bg-good' : 'bg-faint']}></i>
            <span class="truncate text-muted">{app.who.telegram ?? app.who.role ?? ''}</span>
            <span class="ml-auto whitespace-nowrap">{app.who.version ? 'v' + app.who.version : ''}</span>
        </p>
    </div>
</aside>
<main class="min-w-0 px-4 pt-18 pb-16 lg:ml-64 lg:px-[clamp(1.25rem,3.5vw,3.5rem)] lg:pt-9">
    <div class="mx-auto max-w-[104rem]">
        <header class="mb-6 flex min-h-11 items-center justify-between gap-6">
            <h1 bind:this={title} tabindex="-1" class="outline-none">{name}</h1>
            <div class="max-lg:fixed max-lg:top-3 max-lg:right-3 max-lg:z-20"><Theme /></div>
        </header>
        {@render children()}
    </div>
</main>
