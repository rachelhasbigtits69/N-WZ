<!-- The public home page: a card with the logo, the bot's name and version, the way to the dashboard and `LINKS`. -->
<script lang="ts">
    import Book from '@lucide/svelte/icons/book-open';
    import Chat from '@lucide/svelte/icons/message-circle';
    import Code from '@lucide/svelte/icons/git-branch';
    import Plane from '@lucide/svelte/icons/send';
    import { boot } from '#lib/api.ts';
    import { Button, Theme } from '#lib/ui/index.ts';

    const name = String(boot['name'] ?? 'RMLX');
    const LINKS = [
        { to: 'https://t.me/WZMLX_Updates', text: 'Telegram Channel', icon: Plane },
        { to: 'https://t.me/WZMLX_Support', text: 'Support Chat', icon: Chat },
        { to: 'https://github.com/SilentDemonSD/RMLX#readme', text: 'Documentation', icon: Book },
        { to: 'https://github.com/SilentDemonSD/RMLX', text: 'GitHub Repository', icon: Code },
    ];
</script>

<svelte:head><title>{name}</title></svelte:head>
<div class="fixed top-5 right-5"><Theme /></div>
<main class="mx-auto grid min-h-dvh w-full max-w-xl content-center px-5 py-20">
    <div class="grid justify-items-center rounded-[20px] border border-line bg-card px-6 pt-10 pb-6 text-center shadow-float sm:px-9">
        <img src="/assets/logo.svg" alt="" width="68" height="68" />
        <h1 class="mt-5 max-w-full text-3xl wrap-anywhere">{name}</h1>
        <p class="mt-1 text-[0.8125rem] text-faint">Version {boot['version']}</p>
        <p class="mt-3 text-muted">Experience the next generation of workflow automation</p>
        <Button look="main" href="/tasks" data-sveltekit-reload class="mt-7 min-h-11.5 px-7">Go to dashboard</Button>
        <nav aria-label="Links" class="mt-9 grid w-full gap-2.5 sm:grid-cols-2">
            {#each LINKS as link (link.to)}
                <a href={link.to} target="_blank" rel="noopener noreferrer" class="flex min-h-12 items-center gap-3 rounded-field border border-line-strong bg-raised px-4 text-sm transition-colors hover:border-line-hover hover:bg-hover">
                    <link.icon class="size-4.5 shrink-0 text-muted" strokeWidth={1.7} aria-hidden="true" />{link.text}
                </a>
            {/each}
        </nav>
        <p class="mt-8 flex w-full flex-wrap justify-center gap-x-4 gap-y-1 border-t border-line pt-5 text-xs text-faint sm:justify-between">
            <span>Simplify your workflow, maximize your impact</span><span>© 2026 {name}</span>
        </p>
    </div>
</main>
