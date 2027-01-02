// Puts the built site where Rust embeds it: its files into assets/app, its page into templates/app.html. The page's
// inline start script becomes a file, because the server's policy allows no inline script.

import { createHash } from 'node:crypto';
import { cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';

const crate = new URL('../../', import.meta.url);
const files = new URL('assets/app/', crate);
rmSync(files, { recursive: true, force: true });
mkdirSync(files, { recursive: true });
cpSync(new URL('site/build/assets/app/', crate), files, { recursive: true });

let scripts = 0;
const page = readFileSync(new URL('site/build/app.html', crate), 'utf8').replace(/<script>([\s\S]*?)<\/script>/g, (_, code) => {
    const text = code.trim() + '\n';
    const name = `start-${createHash('sha256').update(text).digest('hex').slice(0, 8)}.js`;
    writeFileSync(new URL(name, files), text);
    scripts += 1;
    return `<script src="/assets/app/${name}"></script>`;
});
if (scripts !== 1) throw new Error(`expected one inline script, found ${scripts}`);
writeFileSync(new URL('templates/app.html', crate), page);
