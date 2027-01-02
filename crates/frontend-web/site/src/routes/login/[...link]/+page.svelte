<!-- The sign-in page, also the server's answer to a form that failed. It shows the server's message and the ways that are
     set up: Telegram's popup (`telegram`, which posts the signed user), the web password, and a link from the bot. -->
<script lang="ts">
    import CircleAlert from '@lucide/svelte/icons/circle-alert';
    import Send from '@lucide/svelte/icons/send';
    import { page } from '$app/state';
    import { boot } from '#lib/api.ts';
    import { Button, Field, Theme } from '#lib/ui/index.ts';

    interface Boot { name?: string; message?: string; failed?: boolean; password?: boolean; link?: string | null; bot_id?: string | null }
    interface Login { auth: (ask: { bot_id: string; request_access: string }, done: (user: Record<string, string> | false) => void) => void }
    const { name = 'RMLX', message: said = '', failed: again = false, password = false, link, bot_id }: Boot = boot;
    const message = page.url.searchParams.has('out') ? 'You’re signed out. ' + said : said;
    const refused = again || !password && !link && !bot_id && page.url.pathname !== '/login';
    let failed = $state('');
    const FAILED = 'Telegram login failed.';

    $effect(() => {
        if (!bot_id) return;
        const script = document.createElement('script');
        script.src = 'https://telegram.org/js/telegram-widget.js?22';
        document.head.append(script);
        return () => script.remove();
    });

    function telegram() {
        const login = (window as { Telegram?: { Login?: Login } }).Telegram?.Login;
        failed = login ? '' : FAILED;
        login?.auth({ bot_id: String(bot_id), request_access: 'write' }, async (user) => {
            if (!user) return;
            try {
                const reply = await fetch('/login/telegram', { method: 'POST', body: new URLSearchParams(user), credentials: 'same-origin' });
                if (reply.ok) location.href = '/tasks';
                else failed = reply.status === 403 ? 'You have no access to this website yet. Ask the owner or an admin for it.' : FAILED;
            } catch {
                failed = FAILED;
            }
        });
    }
</script>

{#snippet or()}
    <p class="flex items-center gap-3 text-xs text-faint before:h-px before:flex-1 before:bg-line-strong after:h-px after:flex-1 after:bg-line-strong">or</p>
{/snippet}

<svelte:head><title>Sign in · {name}</title></svelte:head>
<div class="fixed top-5 right-5"><Theme /></div>
<main class="mx-auto grid min-h-dvh w-full max-w-[27rem] content-center gap-7 px-5 py-20">
    <p class="flex min-w-0 items-center justify-center gap-3 text-xl font-bold tracking-tight">
        <img src="/assets/logo.svg" alt="" width="40" height="40" /><span class="min-w-0 wrap-anywhere">{name}</span>
    </p>
    <div class="grid gap-6 rounded-card border border-line bg-card p-6 shadow-float sm:p-8">
        <div class="grid gap-1.5">
            <h1 class="text-[1.375rem]">Sign in</h1>
            {#if refused}
                <p role="alert" class="mt-2 flex gap-2.5 rounded-field bg-bad/10 px-3.5 py-3 text-sm text-bad"><CircleAlert class="mt-0.5 size-4 shrink-0" aria-hidden="true" />{message}</p>
            {:else}
                <p class="text-sm text-muted">{message}</p>
            {/if}
        </div>
        {#if bot_id}
            <div class="grid gap-3">
                <Button look="main" onclick={telegram} class="min-h-11.5 w-full"><Send class="size-4" aria-hidden="true" />Log in with Telegram</Button>
                <p role="alert" class="text-sm text-bad empty:hidden">{failed}</p>
            </div>
        {/if}
        {#if password}
            {#if bot_id}{@render or()}{/if}
            <form method="post" action="/login/password" class="grid gap-4">
                <Field label="Web password" type="password" name="password" autocomplete="current-password" required />
                <Button type="submit" look={bot_id ? 'plain' : 'main'} class="min-h-11.5 w-full">Sign in</Button>
            </form>
        {/if}
        {#if link}
            {#if bot_id || password}{@render or()}{/if}
            <form method="post" action="/login/{link}">
                <Button type="submit" look={bot_id || password ? 'plain' : 'main'} class="min-h-11.5 w-full">{bot_id || password ? 'Sign in with this link' : 'Sign in'}</Button>
            </form>
        {/if}
    </div>
</main>
