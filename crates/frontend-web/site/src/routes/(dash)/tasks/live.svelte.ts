// The task list, live over the events socket. `Live`: `rows` in the order they came and `prompts`, the open questions;
// `show` adds or updates a row, never reviving an ended one and hiding other people's tasks; `begun` claims a new task,
// replaying an end that came first; `load` reads the list, `ask` the questions; `open` and `close` run the socket.
// `act`: a request that notes its error; `plain`: text without markup; `ENDS`: the events that end a task.

import { SvelteMap } from 'svelte/reactivity';
import { get, post, type Reply } from '#lib/api.ts';
import { say } from '#lib/state.svelte.ts';

export interface Task {
    id: number; name?: string | null; state: string | Record<string, unknown>; done: number; total: number; speed: number;
}
export interface Prompt { id: number; task: number; text: string; options?: string[] | null }
export interface Row { task: Task; state: string; ended: boolean; error?: string }
interface News { type: string; event?: string; task?: Task | number; reason?: string; error?: string }

const ENDS: Record<string, string> = { done: 'Done', failed: 'Failed', cancelled: 'Cancelled' };
export const plain = (text: string) => text.replace(/<[^>]*>/g, '');

export async function act<T>(url: string, fields: Record<string, string>): Promise<Reply<T>> {
    const reply = await post<T>(url, fields);
    if (!reply.ok) say(reply.error);
    return reply;
}

export class Live {
    rows = new SvelteMap<number, Row>();
    prompts = $state.raw<Prompt[]>([]);
    everyone = $state(false);
    #early = new Map<number, [Task, string, string?]>();
    #mine: Set<number> | null = null;
    #known = false;
    #gone = false;
    #socket?: WebSocket;
    #retry = 0;

    show(task: Task, event?: string, error?: string): void {
        const row = this.rows.get(task.id);
        if (!row && event && !this.everyone && !this.#mine?.has(task.id)) {
            if (event !== 'added' && event !== 'changed') this.#early.set(task.id, [task, event, error]);
            if (this.#early.size > 50) this.#early.delete(this.#early.keys().next().value!);
            return;
        }
        if (row?.ended) return;
        const end = event ? ENDS[event] : undefined;
        const state = end ?? (typeof task.state === 'string' ? task.state : Object.keys(task.state)[0] ?? '');
        this.rows.set(task.id, { task, state, ended: Boolean(end), error });
    }

    begun(id: number): void {
        this.#mine?.add(id);
        const seen = this.#early.get(id);
        if (seen) this.show(...seen);
        this.#early.delete(id);
    }

    async load(): Promise<void> {
        const everyone = this.everyone;
        const [own, shown] = await Promise.all([
            get<Task[]>('/tasks/list'), everyone ? get<Task[]>('/tasks/list?all=true') : null,
        ]);
        if (this.#gone || everyone !== this.everyone) return;
        if (!own.ok) { say(own.error); return; }
        this.#mine = new Set([...(this.#mine ?? []), ...own.data.map((task) => task.id)]);
        const live = shown?.ok ? shown.data : own.data;
        live.forEach((task) => this.show(task));
        const ids = new Set(live.map((task) => task.id));
        for (const [id, row] of this.rows) if (!ids.has(id) && !row.ended) this.rows.delete(id);
        await this.ask();
    }

    async ask(): Promise<void> {
        const reply = await get<Prompt[]>('/tasks/prompts');
        if (reply.ok && !this.#gone) this.prompts = reply.data;
    }

    open(): void {
        const socket = new WebSocket(location.origin.replace(/^http/, 'ws') + '/api/v1/events');
        this.#socket = socket;
        socket.onmessage = (message) => {
            if (this.#gone) return;
            const news = JSON.parse(message.data) as News;
            if (news.type === 'task' && typeof news.task === 'object') {
                if (news.event === 'added' && !this.rows.has(news.task.id)) void this.load();
                else this.show(news.task, news.event, news.reason || news.error);
            } else if (news.type.startsWith('prompt')) void this.ask();
            else if (news.type === 'ready' || news.type === 'lagged') {
                if (this.#known) void this.load();
                this.#known = true;
            }
        };
        socket.onclose = () => { if (!this.#gone) this.#retry = window.setTimeout(() => this.open(), 3000); };
    }

    close(): void {
        this.#gone = true;
        clearTimeout(this.#retry);
        this.#socket?.close();
    }
}
