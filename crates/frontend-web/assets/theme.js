// The light and dark theme, run before a page draws so that it never flashes. `paint` puts a theme on the page and on
// the browser's bar and says `theme` when it changes; `flip` changes it, and the new one spreads from the pressed
// button like a drop of water (`drop`: its shape at one moment). The choice stays in this browser, open tabs
// follow it, and dark comes first. The player's pages, made without Svelte, get their button from `button`.

(() => {
    const COLOURS = { light: '#F7F4F1', dark: '#080706' };
    const ICONS = {
        light: '<path d="M20 14.5A8.5 8.5 0 0 1 9.5 4 8.5 8.5 0 1 0 20 14.5Z"/>',
        dark: '<circle cx="12" cy="12" r="4"/><path d="M12 3v1.5m0 15V21M3 12h1.5m15 0H21M5.6 5.6l1.1 1.1m10.6 10.6 1.1 1.1m0-12.8-1.1 1.1M6.7 17.3l-1.1 1.1"/>',
    };
    let theme = 'dark';
    try { if (localStorage.getItem('theme') === 'light') theme = 'light'; } catch {}

    function paint() {
        document.documentElement.dataset.theme = theme;
        for (const meta of document.querySelectorAll('meta[name="theme-color"]')) meta.content = COLOURS[theme];
        dispatchEvent(new Event('theme'));
    }

    function change() {
        theme = theme === 'light' ? 'dark' : 'light';
        try { localStorage.setItem('theme', theme); } catch {}
        paint();
    }

    function drop(x, y, reach, at) {
        const wave = Math.min(46, reach * 0.07) * Math.sin(Math.PI * at);
        const points = Array.from({ length: 180 }, (_, i) => {
            const turn = (i / 180) * 2 * Math.PI;
            const edge = Math.max(0, reach * at + wave * (Math.sin(turn * 5 + at * 9) + 0.6 * Math.sin(turn * 8 - at * 13)));
            return `${(x + edge * Math.cos(turn)).toFixed(1)}px ${(y + edge * Math.sin(turn)).toFixed(1)}px`;
        });
        return { clipPath: `polygon(${points.join()})` };
    }

    function flip(event) {
        const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
        if (still || !document.startViewTransition) return change();
        const from = event?.currentTarget?.getBoundingClientRect?.() ?? { left: innerWidth, top: 0, width: 0, height: 0 };
        const x = from.left + from.width / 2, y = from.top + from.height / 2;
        const reach = 1.12 * Math.hypot(Math.max(x, innerWidth - x), Math.max(y, innerHeight - y));
        const root = document.documentElement;
        root.dataset.flow = '';
        const flow = document.startViewTransition(change);
        flow.ready.then(() => root.animate(Array.from({ length: 31 }, (_, i) => drop(x, y, reach, i / 30)), {
            duration: 900, easing: 'cubic-bezier(0.45, 0.05, 0.3, 1)', pseudoElement: '::view-transition-new(root)',
        })).catch(() => {});
        flow.finished.finally(() => { delete root.dataset.flow; });
    }

    function button() {
        const bar = document.querySelector('.topbar');
        if (!bar) return;
        const press = document.createElement('button');
        const draw = () => {
            press.innerHTML = `<svg viewBox="0 0 24 24" aria-hidden="true">${ICONS[theme]}</svg>`;
            press.title = theme === 'light' ? 'Use the dark theme' : 'Use the light theme';
            press.setAttribute('aria-label', press.title);
        };
        press.type = 'button';
        press.className = 'theme';
        press.onclick = flip;
        addEventListener('theme', draw);
        draw();
        bar.append(press);
    }

    window.rmlxTheme = { now: () => theme, flip };
    paint();
    addEventListener('DOMContentLoaded', button);
    addEventListener('storage', (event) => {
        if (event.key !== 'theme') return;
        theme = event.newValue === 'light' ? 'light' : 'dark';
        paint();
    });
})();
