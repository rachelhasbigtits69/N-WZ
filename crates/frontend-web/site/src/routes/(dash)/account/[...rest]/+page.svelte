<!-- The account page: a new API token shown once, the browser sessions with log out, the API tokens and the form that
     creates one. `load`: what the server knows, read again when the address changes; every form posts to the server. -->
<script lang="ts">
    import { page } from '$app/state';
    import { values } from '#lib/api.ts';
    import { say } from '#lib/state.svelte.ts';
    import { Badge, Button, Card, Field, None, Row, Rows, Select } from '#lib/ui/index.ts';

    interface Session { hash: string; created: string; seen: string; expires: string; current: boolean }
    interface Token { id: string; name: string; scope: string; created: string; expires: string; last_used: string; expired: boolean }
    interface Account { csrf?: string; new_token?: string | null; sessions?: Session[]; tokens?: Token[] }

    let account = $state<Account>();
    let secret = $state<HTMLElement>();
    const SCOPES = ['read', 'tasks', 'settings', 'admin'].map((scope) => ({ value: scope, label: scope }));

    $effect(() => {
        void page.url.pathname;
        let left = false;
        values<Account>('/account').then((now) => { if (!left) account = now; });
        return () => { left = true; };
    });

    async function copy() {
        try {
            await navigator.clipboard.writeText(account?.new_token ?? '');
            say('Copied.', true);
        } catch {
            if (secret) getSelection()?.selectAllChildren(secret);
            say('The token is selected. Copy it now.');
        }
    }
</script>

{#snippet proof()}<input type="hidden" name="csrf" value={account?.csrf ?? ''} />{/snippet}

{#if account && !account.sessions}
    <None text="Your account couldn’t be loaded. Reload the page to try again." />
{:else if account}
    {#if account.new_token}
        <section aria-labelledby="new-title" class="mb-6 grid gap-4 rounded-card border border-accent bg-card p-5">
            <div>
                <h2 id="new-title">New token</h2>
                <p class="text-sm text-muted">Copy it now: it won’t be shown again.</p>
            </div>
            <div class="flex flex-wrap items-center gap-3">
                <code bind:this={secret} class="min-w-0 flex-[1_1_18rem] rounded-field border border-line-strong bg-field px-3.5 py-2 text-sm wrap-anywhere select-all">{account.new_token}</code>
                <Button look="main" onclick={copy}>Copy token</Button>
            </div>
        </section>
    {/if}
    <div class="grid items-start gap-x-6 gap-y-8 xl:grid-cols-[minmax(0,5fr)_minmax(0,7fr)]">
        <section aria-labelledby="sessions-title" class="grid gap-3">
            <div class="flex min-h-10 items-center justify-between gap-4">
                <h2 id="sessions-title">Sessions</h2>
                <form method="post" action="/logout">{@render proof()}<Button type="submit" small>Sign out</Button></form>
            </div>
            <Rows>
                {#each account.sessions ?? [] as session (session.hash)}
                    <Row name="Created {session.created}" info="Last seen {session.seen} · Expires {session.expires}">
                        {#snippet state()}{#if session.current}<Badge look="accent" text="This browser" />{/if}{/snippet}
                        <form method="post" action="/account/sessions/end">
                            {@render proof()}
                            <input type="hidden" name="hash" value={session.hash} />
                            <Button type="submit" look="risk" small aria-label="End session created {session.created}">End session</Button>
                        </form>
                    </Row>
                {/each}
            </Rows>
        </section>
        <section aria-labelledby="tokens-title" class="grid gap-3">
            <h2 id="tokens-title" class="flex min-h-10 items-center">API tokens</h2>
            {#if account.tokens?.length}
                <Rows>
                    {#each account.tokens as token (token.id)}
                        <Row name={token.name} info="Created {token.created} · Expires {token.expires} · Last used {token.last_used}">
                            {#snippet state()}<span class="flex gap-1.5"><Badge text={token.scope} />{#if token.expired}<Badge look="bad" text="expired" />{/if}</span>{/snippet}
                            <form method="post" action="/account/tokens/revoke">
                                {@render proof()}
                                <input type="hidden" name="id" value={token.id} />
                                <Button type="submit" look="risk" small aria-label="Revoke {token.name}">Revoke</Button>
                            </form>
                        </Row>
                    {/each}
                </Rows>
            {:else}
                <None text="No API tokens." />
            {/if}
            <Card title="Create a token" class="mt-3">
                <form method="post" action="/account/tokens" class="grid items-start gap-4 sm:grid-cols-2">
                    {@render proof()}
                    <Field label="Name" name="name" maxlength={64} required class="sm:col-span-2" />
                    <Select label="Scope" name="scope" options={SCOPES} value="read" />
                    <Field label="Expires in days (optional, 1 to 3650)" name="days" type="number" min="1" max="3650" />
                    <Button type="submit" look={account.new_token ? 'plain' : 'main'} class="sm:col-span-2 sm:justify-self-start">Create token</Button>
                </form>
            </Card>
        </section>
    </div>
{/if}
