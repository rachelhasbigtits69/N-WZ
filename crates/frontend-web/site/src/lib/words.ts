// Numbers as people read them. `size`: bytes, `age`: seconds as days, hours and minutes.

export function size(bytes: number): string {
    const units = ['B', 'KB', 'MB', 'GB', 'TB'];
    let n = bytes, i = 0;
    while (n >= 1024 && i < 4) { n /= 1024; i++; }
    return n.toFixed(i && n < 100 ? 1 : 0) + ' ' + units[i];
}

export function age(seconds: number): string {
    const days = Math.floor(seconds / 86400), hours = Math.floor((seconds % 86400) / 3600);
    return (days ? days + 'd ' : '') + (hours ? hours + 'h ' : '') + Math.floor((seconds % 3600) / 60) + 'm';
}
