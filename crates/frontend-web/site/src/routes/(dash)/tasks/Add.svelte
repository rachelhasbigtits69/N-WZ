<!-- The add box: links, files picked or dropped, where to send them and the options. `begun` hears each task that
     started, `sent` the end of a round. `how`: the choices as the server takes them; `choose`: keeps fitting files;
     `drop`: leaves one out; `submit`: sends one request a link or file and keeps what failed. -->
<script lang="ts">
    import { onMount, tick } from 'svelte';
    import Down from '@lucide/svelte/icons/chevron-down';
    import File from '@lucide/svelte/icons/file-plus-2';
    import X from '@lucide/svelte/icons/x';
    import { call, post, values } from '#lib/api.ts';
    import { app, say } from '#lib/state.svelte.ts';
    import { Button, Field, Select, Tick } from '#lib/ui/index.ts';

    let { begun, sent }: { begun: (id: number) => void; sent: () => void } = $props();
    let links = $state('');
    let files = $state.raw<globalThis.File[]>([]);
    let mega = $state(false);
    let to = $state('pc');
    let engine = $state('');
    let rename = $state('');
    let extra = $state('');
    let ticks = $state([
        { flag: '-z', label: 'Zip', on: false }, { flag: '-e', label: 'Extract', on: false },
        { flag: '-s', label: 'Choose files', on: false },
    ]);
    let more = $state(false);
    let sending = $state(false);
    let dropping = $state(false);
    let box = $state<HTMLTextAreaElement>();
    let form = $state<HTMLFormElement>();
    let picker = $state<HTMLInputElement>();

    const ENGINES = [
        { value: '', label: 'Best match' }, { value: 'ytdlp', label: 'yt-dlp (video sites)' },
        { value: 'qbittorrent', label: 'qBittorrent' }, { value: 'jdownloader', label: 'JDownloader' },
        { value: 'sabnzbd', label: 'SABnzbd' },
    ];
    const places = $derived([
        { value: 'pc', label: 'This PC (saved folder)' }, { value: 'cloud', label: 'Cloud (Drive or rclone)' },
        { value: 'telegram', label: 'Telegram (' + (app.who.telegram || 'not connected') + ')', disabled: !app.who.telegram },
        ...(mega ? [{ value: 'mega', label: 'MEGA' }] : []),
        { value: 'hosts', label: 'File hosts (Gofile and others)' }, { value: 'copy', label: 'Copy inside the cloud' },
    ]);
    const hidden = $derived([engine && ENGINES.find((one) => one.value === engine)?.label, rename.trim(), extra.trim()]
        .filter(Boolean).join(' · '));

    onMount(async () => {
        box?.focus();
        mega = Boolean((await values<{ mega?: boolean }>('/tasks')).mega);
    });

    function how(): Record<string, string> {
        const flags = ticks.filter((one) => one.on).map((one) => one.flag);
        if (rename.trim()) flags.push('-n ' + rename.trim());
        flags.push(extra.trim());
        return { flags: flags.join(' ').trim(), to, engine };
    }

    function choose(given: globalThis.File[]) {
        const fit = given.filter((file) => /\.(torrent|nzb|dlc)$/i.test(file.name));
        files = [...files, ...fit];
        if (fit.length < given.length) say('Choose a .torrent, .nzb or .dlc file.');
    }

    function drop(file: globalThis.File) {
        files = files.filter((other) => other !== file);
        document.getElementById('pick')?.focus();
    }

    async function submit(event: SubmitEvent) {
        event.preventDefault();
        if (sending) return;
        const lines = links.split('\n').map((line) => line.trim()).filter(Boolean);
        const given = files;
        if (!lines.length && !given.length) { say('Paste a link or choose a file first.'); return; }
        sending = true;
        say();
        const options = how();
        const kept: string[] = [], keptFiles: globalThis.File[] = [];
        let why = '';
        for (const link of lines) {
            const reply = await post<{ id: number }>('/tasks', { link, ...options });
            if (reply.ok) begun(reply.data.id); else { kept.push(link); why = reply.error; }
        }
        for (const file of given) {
            const url = '/tasks/file?' + new URLSearchParams({ name: file.name, ...options });
            const reply = await call<{ id: number }>('POST', url, file, 'application/octet-stream');
            if (reply.ok) begun(reply.data.id); else { keptFiles.push(file); why = reply.error; }
        }
        const failed = kept.length + keptFiles.length;
        links = kept.join('\n');
        files = [...keptFiles, ...files.filter((file) => !given.includes(file))];
        if (failed) say(lines.length + given.length > 1 ? failed + ' didn’t start: ' + why : why);
        sending = false;
        sent();
        await tick();
        if (document.activeElement === document.body) event.submitter?.focus();
    }

    const holdsFiles = (event: DragEvent) => event.dataTransfer?.types.includes('Files');
</script>

<svelte:window
    ondragover={(event) => { if (holdsFiles(event)) { event.preventDefault(); dropping = true; } }}
    ondragleave={(event) => { if (!event.relatedTarget) dropping = false; }}
    ondrop={(event) => {
        if (!holdsFiles(event)) return;
        event.preventDefault();
        dropping = false;
        choose([...event.dataTransfer!.files]);
    }}
/>

<form bind:this={form} onsubmit={submit} class={['mb-8 rounded-card border bg-card transition-colors focus-within:border-line-hover', dropping ? 'border-accent! bg-accent-soft' : 'border-line-strong']}>
    <textarea
        bind:this={box} bind:value={links} name="link" rows="2" aria-label="Links" placeholder="Paste links or magnets, one a line" autocomplete="off" spellcheck="false"
        onkeydown={(event) => { if (event.key === 'Enter' && !event.shiftKey && !event.isComposing) { event.preventDefault(); form?.requestSubmit(); } }}
        class="block field-sizing-content max-h-[40vh] min-h-22 w-full resize-none bg-transparent px-5 pt-4 pb-2 text-base outline-none"
    ></textarea>
    {#if files.length}
        <ul aria-label="Chosen files" class="flex flex-wrap gap-2 px-5 pb-3">
            {#each files as file (file)}
                <li class="flex max-w-full items-center rounded-lg bg-tint pl-3 text-[0.8125rem]">
                    <span class="truncate">{file.name}</span>
                    <button type="button" aria-label="Leave out {file.name}" onclick={() => drop(file)} class="grid size-8 shrink-0 place-items-center rounded-lg text-muted hover:text-text"><X class="size-3.5" aria-hidden="true" /></button>
                </li>
            {/each}
        </ul>
    {/if}
    <div class="flex flex-wrap items-center gap-3 px-5 pb-4">
        <Button id="pick" onclick={() => picker?.click()} class="max-sm:flex-1"><File class="size-4" aria-hidden="true" />Add files</Button>
        <input bind:this={picker} type="file" accept=".torrent,.nzb,.dlc" multiple hidden onchange={() => { choose([...(picker?.files ?? [])]); if (picker) picker.value = ''; }} />
        <span class="text-[0.8125rem] text-faint max-xl:hidden">or drop a .torrent, .nzb or .dlc here</span>
        <div class="ml-auto flex items-center gap-3 max-sm:order-first max-sm:w-full">
            <span aria-hidden="true" class="text-[0.8125rem] whitespace-nowrap text-muted">Send to</span>
            <Select label="Send to" quiet class="w-68 max-sm:w-auto max-sm:min-w-0 max-sm:flex-1" options={places} bind:value={to} />
        </div>
        <Button type="submit" look="main" disabled={sending} class="min-w-32 max-sm:flex-1">Download</Button>
    </div>
    <div class="border-t border-line px-5 py-3">
        <div class="flex flex-wrap items-center gap-x-6 gap-y-3">
            <fieldset class="contents">
                <legend class="sr-only">Options</legend>
                {#each ticks as one (one.flag)}<Tick label={one.label} bind:checked={one.on} />{/each}
            </fieldset>
            <button type="button" aria-expanded={more} aria-controls="more" onclick={() => { more = !more; }} class="ml-auto flex min-h-8 min-w-0 items-center gap-2 rounded-field text-[0.8125rem] text-muted hover:text-text">
                {#if hidden && !more}<span class="truncate text-accent-text">{hidden}</span>{/if}
                <span class="whitespace-nowrap">More options</span><Down class={['size-4 shrink-0 transition-transform', more && 'rotate-180']} aria-hidden="true" />
            </button>
        </div>
        <div id="more" hidden={!more} class="grid gap-4 pt-3 pb-2 md:grid-cols-3">
            <Select label="Download with" options={ENGINES} bind:value={engine} />
            <Field label="New name" bind:value={rename} placeholder="Keep the name" autocomplete="off" />
            <Field label="More options" bind:value={extra} placeholder="-ss 5 -sv" autocomplete="off" spellcheck="false" />
        </div>
    </div>
</form>
