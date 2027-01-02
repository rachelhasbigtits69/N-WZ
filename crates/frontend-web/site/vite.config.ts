// Builds the site: SvelteKit as one static page for every address, its files under /assets/app, Tailwind for the looks.
// `source`: a name for this build made from its source, by which a page left open over an update notices and reloads.
// In `npm run dev`, data and shared assets come from the server named by RMLX, a bot or a stand-in.

import { createHash } from 'node:crypto';
import { readdirSync, readFileSync, statSync } from 'node:fs';

import adapter from '@sveltejs/adapter-static';
import { sveltekit } from '@sveltejs/kit/vite';
import tailwindcss from '@tailwindcss/vite';
import { defineConfig, type ProxyOptions } from 'vite';

const server: ProxyOptions = {
    target: process.env.RMLX ?? 'http://127.0.0.1:8080',
    ws: true,
    bypass: (request) => (request.headers.accept?.includes('text/html') ? request.url : undefined),
};

const source = createHash('sha256');
for (const name of readdirSync('src', { recursive: true, encoding: 'utf8' }).sort()) {
    if (statSync('src/' + name).isFile()) source.update(readFileSync('src/' + name));
}

export default defineConfig({
    plugins: [
        tailwindcss(),
        sveltekit({
            appDir: 'assets/app',
            adapter: adapter({ fallback: 'app.html' }),
            paths: { relative: false },
            version: { name: source.digest('hex').slice(0, 12) },
        }),
    ],
    server: { proxy: { '^/(assets/(?!app)|api|panel|tasks|account|login|logout|ai|app)': server } },
});
