// A setting's value as typed text and back. `shown`: the text its control starts with, empty for a secret; `read`: the
// typed text as a value, `undefined` when it doesn't fit the kind or its limits; `limits`: those limits in words;
// `risk`: what to know before changing the bot's settings that can lock someone out.

import type { Field, Kind } from './words.ts';

const RISKY: Record<string, (value: unknown) => string> = {
    PORT: (value) => 'After a restart, open RMLX on ' + (value === null ? 'its default port' : 'port ' + value)
        + '. If BASE_URL has a port, change it there too. In Docker, the published port must match.',
    BASE_URL: (value) => 'You sign in through this address. If ' + (value || 'an empty address')
        + ' is wrong, you can’t sign in again without editing the settings by hand.',
    WEB_ACCESS_PASSWORD: () => 'This is the password you sign in with. Changing it signs you out everywhere, here too, and ends your API tokens.',
};

export const risk = (kind: Kind, field: Field, value: unknown) => (kind === 'bot' && RISKY[field.key]?.(value)) || '';

export const numeric = (field: Field) => field.kind === 'int' || field.kind === 'float';
export const listed = (field: Field) => field.kind === 'lines' || field.kind === 'ints';

export function shown(field: Field): string {
    if (field.secret) return '';
    if (listed(field)) return Array.isArray(field.value) ? field.value.join('\n') : '';
    return String((field.choices ? field.value || '' : field.value) ?? '');
}

export function read(field: Field, text: string): unknown {
    if (numeric(field)) {
        const n = Number(text);
        if (!/^\s*[+-]?[\d.]+(e[+-]?\d+)?\s*$/i.test(text) || !Number.isFinite(n)) return undefined;
        if (n < (field.min ?? -Infinity) || n > (field.max ?? Infinity)) return undefined;
        return field.kind === 'int' && !Number.isSafeInteger(n) ? undefined : n;
    }
    if (listed(field)) {
        const lines = text.split('\n').map((line) => line.trim()).filter(Boolean);
        if (field.kind === 'lines') return lines;
        const numbers = lines.map(Number);
        return numbers.every(Number.isSafeInteger) ? numbers : undefined;
    }
    return text;
}

export function limits({ min, max }: Field): string {
    if (min != null && max != null) return 'From ' + min + ' to ' + max;
    if (min != null) return 'At least ' + min;
    return max != null ? 'At most ' + max : '';
}
