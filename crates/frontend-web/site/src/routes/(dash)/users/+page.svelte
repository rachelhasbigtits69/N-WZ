<!-- Users: people with role and block badges, groups below, and beside them the `Allow` form. `load` refills the lists,
     `change` makes one request and reloads, `asked` puts a question before it, `acts` are a person's menu. -->
<script lang="ts">
    import { onDestroy, onMount, tick } from 'svelte';
    import { call, get } from '#lib/api.ts';
    import { app, say, sure, told } from '#lib/state.svelte.ts';
    import { Badge, Button, Menu, None, Row, Rows } from '#lib/ui/index.ts';
    import Allow from './Allow.svelte';

    interface User { id: number; telegram: number | null; role: string | null; blocked: boolean | number | null; web: boolean }
    interface Chat { chat: number; thread: number | null }

    let users = $state<User[] | null>(null);
    let chats = $state<Chat[]>([]);
    const owner = $derived(app.who.role === 'Owner');
    let alive = true;
    onDestroy(() => { alive = false; });
    onMount(() => { load(); });

    async function load() {
        const reply = await get<{ users: User[]; chats: Chat[] }>('/panel/users');
        if (!alive || !told(reply)) return;
        ({ users, chats } = reply.data);
    }

    async function change(action: string, telegram: number, more: { minutes?: number | null; thread?: number | null }, text: string) {
        const list = document.activeElement?.closest<HTMLElement>('[data-list]');
        const done = await call('POST', '/panel/users', { action, telegram, ...more });
        if (!alive || !told(done)) return false;
        await load();
        if (!alive) return true;
        say(text, true);
        await tick();
        if (document.activeElement === document.body) list?.focus();
        return true;
    }

    async function asked(question: string, yes: string, run: () => Promise<unknown>) {
        if (await sure(question, yes) && alive) await run();
    }

    const acts = (user: User, id: number) => [
        user.role !== 'Sudo' && (user.web
            ? { label: 'Remove website', run: () => change('disallow_web', id, {}, 'Website access removed.') }
            : { label: 'Allow website', run: () => change('allow_web', id, {}, 'Can now sign in here.') }),
        user.role === 'User' && { label: 'Remove access', run: () => change('disallow', id, {}, 'Access removed.') },
        owner && user.role !== 'Sudo' && {
            label: 'Make admin',
            run: () => asked('Let ' + id + ' manage this bot?', 'Make admin', () => change('add_sudo', id, {}, 'Now an admin.')),
        },
        owner && user.role === 'Sudo' && { label: 'Remove admin', run: () => change('remove_sudo', id, {}, 'No longer an admin.') },
    ];
</script>

<div class="grid items-start gap-6 lg:grid-cols-[minmax(0,1fr)_20rem]">
    <div class="grid min-w-0 gap-3">
        <h2>People</h2>
        <div data-list tabindex="-1" class="outline-none">
            {#if users?.length}
                <Rows>
                    {#each users as user (user.id)}
                        {const id = $derived(user.telegram)}
                        {const name = $derived(String(id || 'Web user ' + user.id))}
                        <Row {name} info={typeof user.blocked === 'number' ? 'Blocked until ' + new Date(user.blocked * 1000).toLocaleString() : ''}>
                            {#snippet state()}
                                <span class="flex flex-wrap gap-1.5">
                                    <Badge text={user.role || 'No access'} look={user.role === 'Owner' || user.role === 'Sudo' ? 'accent' : 'plain'} />
                                    {#if user.web && user.role === 'User'}<Badge text="Website" />{/if}
                                    {#if user.blocked}<Badge text="Blocked" look="bad" />{/if}
                                </span>
                            {/snippet}
                            {#if id && user.role !== 'Owner'}
                                <Button small look="quiet" onclick={() => user.blocked
                                    ? change('unblock', id, {}, 'Unblocked.')
                                    : asked('Block ' + id + '?', 'Block', () => change('block', id, {}, 'Blocked.'))}>{user.blocked ? 'Unblock' : 'Block'}</Button>
                                <Menu about={name} acts={acts(user, id)} />
                            {/if}
                        </Row>
                    {/each}
                </Rows>
            {:else if users}
                <None text="Only you so far." />
            {/if}
        </div>
        <h2 class="mt-3">Groups</h2>
        <div data-list tabindex="-1" class="outline-none">
            {#if chats.length}
                <Rows>
                    {#each chats as chat (chat.chat + ':' + chat.thread)}
                        <Row name={String(chat.chat)} info={chat.thread ? 'Topic ' + chat.thread : ''}>
                            <Button small look="quiet" onclick={() => change('disallow', chat.chat, { thread: chat.thread }, 'Group removed.')}>Remove</Button>
                        </Row>
                    {/each}
                </Rows>
            {:else if users}
                <None text="No groups yet." />
            {/if}
        </div>
    </div>
    <Allow {change} />
</div>
