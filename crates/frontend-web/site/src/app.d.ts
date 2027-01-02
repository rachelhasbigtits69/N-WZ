// What the pages share with theme.js.

declare global {
    interface Window { rmlxTheme: { now: () => 'light' | 'dark'; flip: (event?: Event) => void } }
}
export {};
