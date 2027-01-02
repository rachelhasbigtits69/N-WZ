// The words of the settings pages. `Field`, `Group`: what the server sends; `heading`: a group's name; `title`: a
// readable name for a key, with the known short words in `WORDS` spelled right; `marks`: a field's badges; `spoken`:
// all the filter looks through; `sorted`: splits the bot's long "all other" group by `TOPICS`, the rest stays there, and
// puts the groups in the order of `PARTS`; `parts`: the group names under the menu's headings, unknown ones last.

export interface Field {
    key: string; kind: string; edit: boolean; value?: unknown; help?: string; state?: string; choices?: string[] | null;
    min?: number | null; max?: number | null; secret?: boolean; reset?: boolean; restart?: boolean; own?: boolean;
}
export type Kind = 'user' | 'bot';
export interface Group { name: string; fields: Field[] }

const NAMES: Record<string, string> = {
    general: 'General', leech: 'Telegram uploads', thumb: 'Thumbnails', uphoster: 'File hosts', gofile: 'Gofile',
    buzzheavier: 'BuzzHeavier', pixeldrain: 'PixelDrain', devuploads: 'DevUploads', vikingfile: 'VikingFile',
    streamtape: 'Streamtape', mirror: 'Cloud uploads', rclone: 'rclone', gdrive: 'Google Drive', mega: 'MEGA',
    seedr: 'Seedr', clone: 'Copying', ffset: 'FFmpeg and metadata', ytdlp: 'yt-dlp', ai: 'AI',
    web: 'Web and port', switches: 'Switches', limits: 'Limits', telegram: 'Telegram and database',
    'all other': 'All other settings', files: 'Files', people: 'Users and queue', accounts: 'Telegram accounts',
    engines: 'Download engines', feeds: 'Feeds and search', stream: 'Streaming', images: 'Images',
};

const PARTS: [string, string[]][] = [
    ['Basics', ['general', 'web', 'telegram', 'switches', 'limits', 'people']],
    ['Telegram', ['leech', 'thumb', 'accounts']],
    ['Cloud storage', ['mirror', 'gdrive', 'rclone', 'mega', 'clone']],
    ['File hosting sites', ['uphoster', 'gofile', 'buzzheavier', 'pixeldrain', 'devuploads', 'vikingfile', 'streamtape']],
    ['Downloads', ['engines', 'ytdlp', 'seedr', 'feeds']],
    ['Media', ['ffset', 'stream', 'images']],
];
const REST = 'More';

const WORDS: Record<string, string> = {
    AI: 'AI', API: 'API', ARIA2: 'aria2', ARIA2C: 'aria2', BUZZHEAVIER: 'BuzzHeavier', CAT: 'categories', CMD: 'command',
    CMDS: 'commands', CORS: 'CORS', CPU: 'CPU', DESP: 'description', DEVUPLOADS: 'DevUploads', DL: 'download',
    EXCEP: 'exempt', FF: 'FFmpeg', FFMPEG: 'FFmpeg', GD: 'Google Drive', GDRIVE: 'Google Drive', GITHUB: 'GitHub',
    GOFILE: 'Gofile', HYDRA: 'Hydra', ID: 'ID', IDS: 'IDs', IMG: 'image', INC: 'incomplete', IP: 'IP',
    JD: 'JDownloader', LANG: 'language', MCP: 'MCP', MEDIAINFO: 'MediaInfo', MEGA: 'MEGA', MEM: 'memory',
    MSG: 'message', NZB: 'NZB', PASS: 'password', PIXELDRAIN: 'PixelDrain', PM: 'PM', QBIT: 'qBittorrent',
    RC: 'rclone', RCLONE: 'rclone', RSS: 'RSS', SA: 'service account', SABNZBD: 'SABnzbd', SEEDR: 'Seedr', STREAMTAPE: 'Streamtape',
    TELEGRAM: 'Telegram', TG: 'Telegram', TMDB: 'TMDB', TTL: 'TTL', UI: 'UI', URL: 'URL', URLS: 'URLs',
    VIKINGFILE: 'VikingFile', YT: 'YouTube', YTDLP: 'yt-dlp',
};

const TOPICS: [string, RegExp][] = [
    ['people', /^(QUEUE_|SUDO_|BLACKLIST_|BOT_MAX_|USER_MAX_|USER_TIME_|FORCE_SUB_|VERIFY_|LOGIN_PASS|EXCEP_)/],
    ['leech', /^(LEECH_|AS_DOCUMENT|EQUAL_SPLITS|MEDIA_GROUP|SHOW_MEDIAINFO|AUTO_THUMBNAIL|THUMBNAIL_|HYPER_|USE_HYPER|TRANSMISSION_)/],
    ['accounts', /^(USER_SESSION|HELPER_|EXPORT_SESSION)/],
    ['mirror', /^(MIRROR_|MEGA_|SEEDR_)/],
    ['gdrive', /^(GDRIVE_|GD_|DRIVE_|INDEX_URL|IS_TEAM_|STOP_DUPLICATE|USE_SERVICE_)/],
    ['rclone', /^RCLONE_/],
    ['uphoster', /^(UPHOSTER_|GOFILE_|BUZZHEAVIER_|PIXELDRAIN_|DEVUPLOADS_|VIKINGFILE_|STREAMTAPE_)/],
    ['clone', /^CLONE_/],
    ['engines', /^(ARIA2C_|QBIT_|SABNZBD_|USENET_|JD_|HYDRA_|TORRENT_|DAEMON_|DEFAULT_(DIRECT|TORRENT)_)/],
    ['ytdlp', /^(YT_|USE_DEFAULT_COOKIE)/],
    ['ffset', /^(FFMPEG_|ALLOW_USER_FFMPEG|(AUDIO_|VIDEO_|SUBTITLE_)?METADATA$)/],
    ['feeds', /^(RSS_|SEARCH_)/],
    ['stream', /^(STREAM_|TMDB_)/],
    ['images', /^(IMG_|IMAGES$|USE_IMAGES)/],
    ['ai', /^AI_/],
];

export const heading = (name: string) => NAMES[name] ?? name;

export function title(key: string): string {
    if (!/^[A-Z][A-Z0-9_]*$/.test(key)) return key;
    const text = key.replace('YT_DLP', 'YTDLP').split('_').map((word) => WORDS[word] ?? word.toLowerCase()).join(' ');
    return /^(rclone|aria2|yt-dlp|qBittorrent)\b/.test(text) ? text : text[0].toUpperCase() + text.slice(1);
}

export const help = (field: Field) => (field.help ?? '').replace(/<[^>]*>/g, '');

export const marks = (field: Field) =>
    [field.own && 'changed', field.restart && 'after a restart', !field.edit && 'read only'].filter((text) => typeof text === 'string');

export const spoken = (field: Field) =>
    [title(field.key), field.key, help(field), ...marks(field), ...(field.choices ?? [])].join(' ').toLowerCase();

export function parts(names: string[]): { name: string; groups: string[] }[] {
    const known = PARTS.flatMap(([, groups]) => groups);
    return [...PARTS.map(([name, groups]) => ({ name, groups: groups.filter((group) => names.includes(group)) })),
        { name: REST, groups: names.filter((name) => !known.includes(name)) }].filter(({ groups }) => groups.length > 0);
}

export function sorted(groups: Group[]): Group[] {
    const split = groups.flatMap((group) => {
        if (group.name !== 'all other') return [group];
        const topic = (field: Field) => TOPICS.find(([, keys]) => keys.test(field.key))?.[0] ?? group.name;
        return [...TOPICS.map(([name]) => name), group.name]
            .map((name) => ({ name, fields: group.fields.filter((field) => topic(field) === name) }));
    }).filter((group) => group.fields.length > 0);
    const order = parts(split.map((group) => group.name)).flatMap((part) => part.groups);
    return split.sort((a, b) => order.indexOf(a.name) - order.indexOf(b.name));
}
