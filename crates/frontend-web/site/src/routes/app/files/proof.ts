// How the selector reaches the bot, in Telegram or a browser. `telegram`: loads Telegram's script, opens the mini app
// fully and keeps its signed proof; `paint`: gives Telegram's own bars the page's colour; `inside`, `close`: whether
// it's a mini app, and closing it; `ready`: whether the caller has a proof; `ask`: a request with that proof in a header, or else the link's key; `why`: a failed answer in words.

interface App {
    initData?: string; platform?: string; ready: () => void; expand: () => void; close?: () => void; disableVerticalSwipes?: () => void;
    setHeaderColor?: (colour: string) => void; setBackgroundColor?: (colour: string) => void;
}
export interface Answer<T> { ok: boolean; status: number; data: (T & { error?: string }) | null; message?: string }

const search = new URLSearchParams(location.search);
const shaped = (value: string | null, pattern: RegExp) => (value && pattern.test(value) ? value : null);
const prompt = shaped(search.get('prompt'), /^\d{1,19}$/);
const key = shaped(search.get('key'), /^[A-Za-z0-9_-]{1,64}$/);
let app: App | undefined;
let proof = '';

export async function telegram(): Promise<void> {
    await new Promise<unknown>((done) => {
        const script = document.createElement('script');
        script.src = 'https://telegram.org/js/telegram-web-app.js';
        script.onload = script.onerror = done;
        document.head.append(script);
    });
    const found = (window as { Telegram?: { WebApp?: App } }).Telegram?.WebApp;
    if (!found || !(found.initData || found.platform)) return;
    app = found;
    proof = found.initData ?? '';
    try {
        found.ready();
        found.expand();
        found.disableVerticalSwipes?.();
    } catch {}
    paint();
}

export function paint(): void {
    const colour = document.querySelector<HTMLMetaElement>('meta[name="theme-color"]')?.content;
    if (!app || !colour) return;
    try {
        app.setHeaderColor?.(colour);
        app.setBackgroundColor?.(colour);
    } catch {}
}

export const inside = () => Boolean(app?.close);
export const close = () => app?.close?.();

export const ready = () => Boolean(prompt && (proof || key));

export async function ask<T>(mode: string, method: string, body?: unknown): Promise<Answer<T>> {
    const url = `/app/files/torrent?prompt=${prompt}&mode=${mode}` + (proof ? '' : `&key=${key}`);
    const options: RequestInit = { method };
    if (proof) options.headers = { 'X-Telegram-Init-Data': proof };
    if (body !== undefined) options.body = JSON.stringify(body);
    try {
        const reply = await fetch(url, options);
        return { ok: reply.ok, status: reply.status, data: await reply.json().catch(() => null) };
    } catch (error) {
        return { ok: false, status: 0, data: null, message: error instanceof Error ? error.message : '' };
    }
}

export function why(answer: Answer<unknown>): string {
    if (answer.status === 0) return `Could not reach the server. ${answer.message}`;
    return answer.data?.error || `Something went wrong (status ${answer.status}).`;
}
