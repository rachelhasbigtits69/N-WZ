<!-- Beside the listing: find in Google Drive by words, and count or delete what a Drive link or rclone path names. -->
<script lang="ts">
    import { Button, Field } from '#lib/ui/index.ts';

    interface Props {
        find: (words: string) => Promise<unknown>; count: (body: object) => Promise<unknown>;
        remove: (body: object, name: string) => Promise<unknown>;
    }
    let { find, count, remove }: Props = $props();
    let words = $state('');
    let link = $state('');
    let finding = $state(false);
    let counting = $state(false);

    async function submitFind(event: SubmitEvent) {
        event.preventDefault();
        finding = true;
        await find(words);
        finding = false;
    }

    async function submitCount(event: SubmitEvent) {
        event.preventDefault();
        counting = true;
        await count({ link });
        counting = false;
    }

    async function drop() {
        const at = link.trim();
        if (at) await remove({ link: at }, at);
    }
</script>

<aside aria-label="Find and links" class="grid min-w-0 gap-4 md:grid-cols-2 xl:grid-cols-1">
    <form onsubmit={submitFind} class="grid content-start gap-3 rounded-card border border-line bg-card p-4 sm:p-5">
        <Field label="Find in Google Drive" type="search" required bind:value={words} />
        <Button type="submit" disabled={finding} class="justify-self-start">Find</Button>
    </form>
    <form onsubmit={submitCount} class="grid content-start gap-3 rounded-card border border-line bg-card p-4 sm:p-5">
        <Field label="Drive link or rclone path" required bind:value={link} />
        <div class="flex flex-wrap justify-between gap-2">
            <Button type="submit" disabled={counting}>Count</Button>
            <Button look="risk" onclick={drop}>Delete</Button>
        </div>
    </form>
</aside>
