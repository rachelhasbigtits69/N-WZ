// Talks to the bot. `boot`: the values the server put in the page (csrf, name, and what one page needs); `values`: the
// same for a page opened from another; `token`: the CSRF token, for a form; `call`, `get`, `post`: requests that carry the CSRF token and always answer a
// `Reply`, with an error in plain words; a lost session goes to the sign-in page.

export type Reply<T> = { ok: true; data: T; error?: undefined } | { ok: false; error: string; data?: undefined };

const WHY: Record<number, string> = {
    403: 'You aren’t allowed to do that.', 408: 'That took too long. Try again.', 413: 'That’s too big.',
    429: 'Too many requests. Wait a moment.',
};

function read(): Record<string, unknown> {
    try { return JSON.parse(document.getElementById('boot')?.textContent ?? '{}'); } catch { return {}; }
}

export const boot: Record<string, unknown> = read();
const born = location.pathname;
let used = false;
let csrf = boot['csrf'];

export async function values<T>(path: string): Promise<T> {
    const mine = !used && 'csrf' in boot && (born + '/').startsWith(path + '/');
    used = true;
    if (mine) return boot as T;
    const reply = await call<Record<string, unknown>>('GET', path);
    if (reply.ok) csrf = reply.data['csrf'];
    return (reply.data ?? {}) as T;
}

export const token = () => String(csrf ?? '');

export async function call<T = unknown>(method: string, url: string, body?: unknown, type?: string): Promise<Reply<T>> {
    const form = body instanceof URLSearchParams;
    const headers: Record<string, string> = { Accept: 'application/json', 'X-CSRF-Token': token() };
    if (body !== undefined && !form) headers['Content-Type'] = type ?? 'application/json';
    const raw = body === undefined || form || type !== undefined;
    try {
        const reply = await fetch(url, {
            method, headers, credentials: 'same-origin', body: raw ? (body as BodyInit) : JSON.stringify(body),
        });
        if (reply.status === 401 || (reply.redirected && new URL(reply.url).pathname === '/login')) {
            location.href = '/login';
            return { ok: false, error: 'Sign in again.' };
        }
        const json = (reply.headers.get('Content-Type') ?? '').includes('json');
        const data = reply.status === 204 ? null : await (json ? reply.json() : reply.text());
        if (reply.ok) return { ok: true, data };
        return { ok: false, error: (json && data.error) || WHY[reply.status] || 'That didn’t work.' };
    } catch {
        return { ok: false, error: 'RMLX can’t be reached. Is it running?' };
    }
}

export const get = <T = unknown>(url: string) => call<T>('GET', url);
export const post = <T = unknown>(url: string, fields: Record<string, string>) =>
    call<T>('POST', url, new URLSearchParams(fields));
