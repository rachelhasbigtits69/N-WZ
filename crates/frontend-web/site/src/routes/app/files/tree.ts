// The file tree of the selector. `Entry`: a folder or file as the server sends it; `count`: files and bytes, all and
// chosen, of every folder in one pass; `whole`: whether all of a list is chosen; `choose`, `invert`: change the
// choice; `order`: sorts a folder's entries by name or size.

export interface Entry {
    id: string | number; name: string; type: 'folder' | 'file';
    size?: number; selected?: boolean; progress?: number; children?: Entry[];
}
export interface Sum { files: number; bytes: number; chosen: number; taken: number }
export type Sums = Map<Entry, Sum>;

export function count(entries: Entry[], sums: Sums = new Map()): { all: Sum; sums: Sums } {
    const all: Sum = { files: 0, bytes: 0, chosen: 0, taken: 0 };
    for (const entry of entries) {
        const bytes = entry.size ?? 0, on = Boolean(entry.selected);
        const sum = entry.type === 'folder'
            ? count(entry.children ?? [], sums).all
            : { files: 1, bytes, chosen: on ? 1 : 0, taken: on ? bytes : 0 };
        sums.set(entry, sum);
        all.files += sum.files;
        all.bytes += sum.bytes;
        all.chosen += sum.chosen;
        all.taken += sum.taken;
    }
    return { all, sums };
}

export const whole = (entries: Entry[], sums: Sums) =>
    entries.every((entry) => sums.get(entry)?.chosen === sums.get(entry)?.files);

export function choose(entries: Entry[], on: boolean): void {
    for (const entry of entries) {
        if (entry.type === 'file') entry.selected = on;
        else choose(entry.children ?? [], on);
    }
}

export function invert(entries: Entry[]): void {
    for (const entry of entries) {
        if (entry.type === 'file') entry.selected = !entry.selected;
        else invert(entry.children ?? []);
    }
}

export function order(entries: Entry[], sums: Sums, by: 'name' | 'size', up: boolean): Entry[] {
    const keyed = entries.map((entry) => ({ entry, key: by === 'name' ? entry.name.toLowerCase() : sums.get(entry)?.bytes ?? 0 }));
    keyed.sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0) * (up ? 1 : -1));
    return keyed.map(({ entry }) => entry);
}
