// What several parts of the site share. `meet`: loads the signed-in user, `admin`: whether they manage the bot; `say` and
// `told`: a passing note, and one for a reply; `sure`: a yes or no question; `start`: begins a download.

import { get, post, type Reply } from './api.ts';

export interface Me { role?: string; telegram?: string | null; version?: string; port?: number; url?: string | null; ai?: boolean }
interface Question { title: string; yes: string; about: string; answer: (yes: boolean) => void }

export const app = $state<{ who: Me; note: { text: string; good: boolean } | null; question: Question | null }>({
    who: {}, note: null, question: null,
});
export async function meet(): Promise<void> {
    const reply = await get<Me>('/panel/me');
    if (reply.ok) app.who = reply.data;
}

export const admin = () => app.who.role === 'Sudo' || app.who.role === 'Owner';

let fading = 0;
export function say(text?: string | null, good = false): void {
    clearTimeout(fading);
    app.note = text ? { text, good } : null;
    if (text) fading = window.setTimeout(() => { app.note = null; }, good ? 5000 : 12000);
}

export function told<T>(reply: Reply<T>, good?: string): reply is { ok: true; data: T } {
    say(reply.ok ? good : reply.error, reply.ok);
    return reply.ok;
}

export const sure = (title: string, yes: string, about = '') =>
    new Promise<boolean>((answer) => { app.question = { title, yes, about, answer }; });

export const start = async (link: string, to = 'pc', name = 'download') =>
    told(await post('/tasks', { link, to }), 'Started: ' + name + '. See Downloads.');
