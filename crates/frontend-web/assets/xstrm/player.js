// Two custom video elements for the player page. `loadAVPlayer`: fetches the decoder once; `LibmediaVideoElement`:
// plays through it what the browser can't, running its calls in turn (`#run`, `#settle`); `MergedVideoElement`: joins
// a video's parts into one timeline (`setParts`, `#locate`), preloads the next part and swaps it in (`#preload`,
// `#handoff`, `#swap`).

import { CustomVideoElement } from "/assets/vendor/custom-media-element.js";

const STREAM_BASE = document.querySelector('meta[name="stream-base"]')?.content || location.origin;

const AVPLAYER_SRC =
    "https://cdn.jsdelivr.net/npm/@libmedia/avplayer@1.3.1/dist/umd/avplayer.js";

let loading = null;

function loadAVPlayer() {
    if (window.AVPlayer) return Promise.resolve(window.AVPlayer);
    if (loading) return loading;
    loading = new Promise((ok, no) => {
        const sc = document.createElement("script");
        sc.src = AVPLAYER_SRC;
        sc.crossOrigin = "anonymous";
        sc.onload = () => window.AVPlayer
            ? ok(window.AVPlayer)
            : no(new Error("AVPlayer global missing"));
        sc.onerror = () => no(new Error("decoder failed to load"));
        document.head.appendChild(sc);
    });
    return loading;
}

const MEDIA_CONTEXT = Symbol.for("@videojs/media");

class ContextEvent extends Event {
    constructor(context, contextTarget, callback, subscribe) {
        super("context-request", { bubbles: true, composed: true });
        this.context = context;
        this.contextTarget = contextTarget;
        this.callback = callback;
        this.subscribe = subscribe;
    }
}

class LibmediaVideoElement extends CustomVideoElement {
    static tagName = "libmedia-video";

    static preload() {
        return loadAVPlayer().catch(() => { });
    }

    static observedAttributes = [
        ...(CustomVideoElement.observedAttributes || []), "src"
    ];

    #player = null;
    #host = null;
    #time = 0;
    #dur = 0;
    #paused = true;
    #ended = false;
    #ready = 0;
    #vol = 1;
    #muted = false;
    #rate = 1;
    #streams = [];
    #starting = false;
    #mounted = false;
    #loaded = false;
    #started = false;
    #primed = false;
    #pendingSeek = null;
    #subsOn = false;
    #queue = Promise.resolve();
    #setMedia = null;
    #unsub = null;

    constructor() {
        super();
        this.#host = document.createElement("div");
        Object.assign(this.#host.style, {
            position: "absolute", inset: "0", zIndex: "1"
        });
    }

    #mount() {
        if (this.#mounted) return;
        const root = this.shadowRoot;
        if (!root) return;
        this.#mounted = true;
        const css = document.createElement("style");
        css.textContent = ":host{display:block;position:relative;"
            + "width:100%;height:100%}"
            + "canvas,video{width:100%!important;height:100%!important;"
            + "object-fit:contain;background:#000000}";
        root.appendChild(css);
        root.appendChild(this.#host);
        const native = this.nativeEl;
        if (native) native.style.visibility = "hidden";
    }

    connectedCallback() {
        try { super.connectedCallback(); } catch (e) { }
        this.#mount();
        this.#claimPlayer();
    }

    #claimPlayer() {
        const self = this;
        this.dispatchEvent(new ContextEvent(
            MEDIA_CONTEXT,
            this,
            function (value, unsubscribe) {
                if (unsubscribe) self.#unsub = unsubscribe;
                self.#setMedia = (value && value.setMedia) || null;
                if (self.isConnected && self.#setMedia) {
                    self.#setMedia(self);
                }
            },
            true
        ));
    }

    get streams() { return this.#streams; }
    get player() { return this.#player; }

    attributeChangedCallback(name, was, now) {
        if (name === "src") {
            if (now && now !== was) this.#boot(now);
            return;
        }
        try { super.attributeChangedCallback(name, was, now); } catch (e) { }
    }

    get src() { return this.getAttribute("src") || ""; }
    set src(v) { this.setAttribute("src", v); }

    #emit(type) { this.dispatchEvent(new Event(type)); }

    #seconds(pts) {
        const v = Number(pts);
        if (!isFinite(v) || v < 0) return 0;
        return v / 1000;
    }

    #durationFrom(streams) {
        let best = 0;
        for (const t of streams) {
            if (!t || !t.duration) continue;
            const tb = t.timeBase;
            const d = Number(t.duration);
            if (!isFinite(d) || d <= 0) continue;
            const secs = tb && Number(tb.den) > 0
                ? d * (Number(tb.num) || 1) / Number(tb.den)
                : d / 1000;
            if (secs > best) best = secs;
        }
        return best;
    }

    async #boot(url) {
        if (this.#starting) return;
        this.#mount();
        this.#starting = true;
        this.#loaded = false;
        this.#started = false;
        this.#primed = false;
        this.#pendingSeek = null;
        this.#emit("loadstart");
        try {
            const AVPlayer = await loadAVPlayer();
            if (this.#player) {
                try { await this.#player.destroy(); } catch (e) { }
                this.#player = null;
            }
            const p = new AVPlayer({
                container: this.#host,
                isLive: false
            });
            this.#player = p;

            p.on("time", (pts) => {
                this.#time = this.#seconds(pts);
                this.#emit("timeupdate");
            });
            p.on("played", () => {
                this.#paused = false; this.#ended = false; this.#emit("play");
            });
            p.on("playing", () => {
                this.#paused = false; this.#emit("playing");
            });
            p.on("paused", () => { this.#paused = true; this.#emit("pause"); });
            p.on("ended", () => {
                this.#paused = true; this.#ended = true; this.#emit("ended");
            });
            p.on("seeking", () => this.#emit("seeking"));
            p.on("seeked", () => this.#emit("seeked"));
            p.on("error", (e) => {
                console.error("[wzx] libmedia-video", e);
                this.#emit("error");
            });

            await p.load(url);
            this.#loaded = true;
            this.#streams = p.getStreams ? p.getStreams() : [];
            this.#dur = this.#durationFrom(this.#streams);
            this.#ready = 4;
            this.#emit("durationchange");
            this.#emit("loadedmetadata");
            this.#emit("canplay");
            this.dispatchEvent(new CustomEvent("libmediastreams", {
                detail: this.#streams, bubbles: true
            }));
        } catch (e) {
            console.error("[wzx] libmedia-video boot", e);
            this.#emit("error");
        } finally {
            this.#starting = false;
        }
    }

    prime() {
        if (this.#primed) return Promise.resolve(true);
        if (!this.#loaded) return Promise.resolve(false);
        this.#primed = true;
        const self = this;
        return new Promise(function (done) {
            let settled = false;
            const stop = function (ok) {
                if (settled) return;
                settled = true;
                clearTimeout(timer);
                self.removeEventListener("timeupdate", tick);
                self.removeEventListener("error", bad);
                try { self.pause(); } catch (e) { }
                done(ok);
            };
            const tick = function () { stop(true); };
            const bad = function () { stop(false); };
            const timer = setTimeout(function () { stop(false); }, 20000);
            self.addEventListener("timeupdate", tick);
            self.addEventListener("error", bad);
            try {
                self.muted = true;
                const p = self.play();
                if (p && p.catch) p.catch(function () { stop(false); });
            } catch (e) { stop(false); }
        });
    }

    #run(fn) {
        const step = () => fn();
        const next = this.#queue.then(step, step);
        this.#queue = next.then(() => { }, () => { });
        return next;
    }

    #playable(st) { return st === 4 || st === 7 || st === 8; }

    #active(st) { return st === 5 || st === 6; }

    #transient(st) { return st === 2 || st === 3 || st === 10; }

    async #settle() {
        const p = this.#player;
        if (!p) return;
        for (let i = 0; i < 80 && this.#transient(p.status); i++) {
            await new Promise((r) => setTimeout(r, 25));
        }
    }

    #applySubs() {
        const p = this.#player;
        if (!p || typeof p.setSubtitleEnable !== "function") return;
        try { p.setSubtitleEnable(this.#subsOn); } catch (e) { }
    }

    async #doPlay() {
        const p = this.#player;
        if (!p || !this.#loaded) return;
        await this.#settle();
        if (this.#active(p.status)) {
            this.#started = true;
        } else if (this.#playable(p.status)) {
            await p.play();
            this.#started = true;
        } else {
            this.#paused = true;
            this.#emit("pause");
            return;
        }
        this.#applySubs();
        if (this.#pendingSeek !== null) {
            const at = this.#pendingSeek;
            this.#pendingSeek = null;
            await this.#doSeek(at);
        }
    }

    async #doPause() {
        const p = this.#player;
        if (!p || !this.#started) return;
        await this.#settle();
        if (this.#active(p.status)) p.pause();
    }

    async #doSeek(secs) {
        const p = this.#player;
        if (!p) return;
        const ms = Math.max(0, Math.round(secs * 1000));
        this.#emit("seeking");
        try {
            await p.seek(BigInt(ms));
        } catch (e) {
            try { await p.seek(ms); } catch (e2) { }
        }
        this.#applySubs();
        this.#emit("seeked");
        this.#emit("timeupdate");
    }

    async #doSelect(kind, id) {
        const p = this.#player;
        if (!p) return;
        await this.#settle();
        if (kind === "audio") {
            const at = this.#time;
            await p.selectAudio(id);
            await this.#settle();
            let now = at;
            try { now = Number(p.currentTime) / 1000; } catch (e) { }
            if (this.#started && Math.abs(now - at) > 2) {
                await this.#doSeek(at);
            }
        } else if (Number(id) < 0) {
            this.#subsOn = false;
        } else {
            this.#subsOn = true;
            const cur = p.selectedSubtitleStream;
            if (!cur || cur.id !== Number(id)) {
                try { await p.selectSubtitle(id); } catch (e) { }
            }
        }
        await this.#settle();
        this.#applySubs();
        if (kind !== "audio" && this.#subsOn && this.#started) {
            await this.#doSeek(this.#time);
        }
    }

    play() {
        this.#paused = false;
        this.#emit("play");
        return this.#run(() => this.#doPlay());
    }

    pause() {
        this.#paused = true;
        this.#emit("pause");
        this.#run(() => this.#doPause());
    }

    get paused() { return this.#paused; }
    get ended() { return this.#ended; }
    get seeking() { return false; }
    get readyState() { return this.#ready; }
    get duration() { return this.#dur || NaN; }
    #ranges() {
        const self = this;
        return {
            get length() { return self.#dur > 0 ? 1 : 0; },
            start: function () { return 0; },
            end: function () { return self.#dur; }
        };
    }

    get buffered() { return this.#ranges(); }
    get seekable() { return this.#ranges(); }
    get videoWidth() { return (this.#host && this.#host.clientWidth) || 0; }
    get videoHeight() { return (this.#host && this.#host.clientHeight) || 0; }

    get currentTime() { return this.#time; }
    set currentTime(v) {
        const t = Number(v);
        if (!isFinite(t) || t < 0) return;
        this.#time = t;
        if (!this.#player || !this.#started) {
            this.#pendingSeek = t;
            this.#emit("timeupdate");
            return;
        }
        this.#run(() => this.#doSeek(t));
    }

    get volume() { return this.#vol; }
    set volume(v) {
        this.#vol = Math.max(0, Math.min(1, Number(v)));
        try { this.#player && this.#player.setVolume(this.#muted ? 0 : this.#vol); }
        catch (e) { }
        this.#emit("volumechange");
    }

    get muted() { return this.#muted; }
    set muted(v) {
        this.#muted = !!v;
        try { this.#player && this.#player.setVolume(this.#muted ? 0 : this.#vol); }
        catch (e) { }
        this.#emit("volumechange");
    }

    get playbackRate() { return this.#rate; }
    set playbackRate(v) {
        this.#rate = Number(v) || 1;
        try { this.#player && this.#player.setPlaybackRate(this.#rate); }
        catch (e) { }
        this.dispatchEvent(new Event("ratechange"));
    }

    selectAudio(id) {
        return this.#run(() => this.#doSelect("audio", id));
    }

    selectSubtitle(id) {
        return this.#run(() => this.#doSelect("subtitle", id));
    }

    disconnectedCallback() {
        try { this.#setMedia && this.#setMedia(null); } catch (e) { }
        try { this.#unsub && this.#unsub(); } catch (e) { }
        this.#unsub = null;
        this.#setMedia = null;
        try { this.#player && this.#player.destroy(); } catch (e) { }
        this.#player = null;
        try { super.disconnectedCallback(); } catch (e) { }
    }
}

if (!customElements.get("libmedia-video")) {
    customElements.define("libmedia-video", LibmediaVideoElement);
}

const MERGE_NOISE = [
    "durationchange", "emptied", "abort", "loadstart",
    "suspend", "canplaythrough"
];
const PRELOAD_LEAD = 15;
const MAX_RELOADS = 2;
const SWITCH_LEAD = 0.35;
const PRELOAD_COOLDOWN = 8000;
const RETIRE_DELAY = 80;

class MergedVideoElement extends CustomVideoElement {
    static tagName = "merged-video";

    static observedAttributes = [
        ...(CustomVideoElement.observedAttributes || [])
    ];

    #parts = [];
    #i = 0;
    #total = 0;
    #kind = "native";
    #live = null;
    #idle = null;
    #idleAt = -1;
    #wantPlay = false;
    #announced = false;
    #mounted = false;
    #vol = 1;
    #muted = false;
    #rate = 1;
    #streams = [];
    #audioNth = null;
    #retried = {};
    #reloads = {};
    #busy = false;
    #queued = null;
    #warmed = {};
    #cold = {};
    #retiring = new Set();
    #fellBack = false;
    #setMedia = null;
    #unsub = null;

    #mount() {
        if (this.#mounted) return;
        const root = this.shadowRoot;
        if (!root) return;
        this.#mounted = true;
        const css = document.createElement("style");
        css.textContent = ":host{display:block;position:relative;"
            + "width:100%;height:100%}"
            + "video,libmedia-video{position:absolute;inset:0;"
            + "width:100%!important;height:100%!important;"
            + "object-fit:contain;background:#000000}"
            + ".mv-idle{visibility:hidden;pointer-events:none;z-index:0}"
            + ".mv-live{visibility:visible;z-index:1}";
        root.appendChild(css);
        const base = root.querySelector("video");
        if (base) base.style.display = "none";
        root.addEventListener("context-request", (ev) => {
            if (ev.contextTarget !== this) ev.stopPropagation();
        }, true);
    }

    connectedCallback() {
        try { super.connectedCallback(); } catch (e) { }
        this.#mount();
        this.#claimPlayer();
    }

    #claimPlayer() {
        const self = this;
        this.dispatchEvent(new ContextEvent(
            MEDIA_CONTEXT,
            this,
            function (value, unsubscribe) {
                if (unsubscribe) self.#unsub = unsubscribe;
                self.#setMedia = (value && value.setMedia) || null;
                if (self.isConnected && self.#setMedia) {
                    self.#setMedia(self);
                }
            },
            true
        ));
    }

    disconnectedCallback() {
        try { this.#setMedia && this.#setMedia(null); } catch (e) { }
        try { this.#unsub && this.#unsub(); } catch (e) { }
        this.#unsub = null;
        this.#setMedia = null;
        this.#drop(this.#idle);
        this.#drop(this.#live);
        for (const node of this.#retiring) this.#drop(node);
        this.#retiring.clear();
        this.#idle = null;
        this.#live = null;
        try { super.disconnectedCallback(); } catch (e) { }
    }


    #recount() {
        let at = 0;
        for (const p of this.#parts) {
            p.start = at;
            p.span = Math.max(0, (p.dur || 0) - (p.trim || 0));
            if (!p.dead) at += p.span;
        }
        this.#total = at;
    }

    setParts(parts, atGlobal, kind) {
        this.#mount();
        this.#kind = kind === "avp" ? "avp" : "native";
        this.#parts = (parts || []).map((p) => ({
            url: STREAM_BASE + "/stream/"
                + encodeURIComponent(p.token),
            token: p.token,
            name: p.name || "",
            dur: Number(p.dur) || 0,
            trim: Number(p.trim) || 0,
            start: 0,
            span: 0,
            dead: false
        }));
        this.#recount();
        this.#warmed = {};
        this.#cold = {};
        const at = Math.max(0, Number(atGlobal) || 0);
        const seat = this.#locate(at);
        return this.#goto(seat.index, seat.local, false);
    }

    useAdvanced(atGlobal, wantAudioNth) {
        if (typeof wantAudioNth === "number") {
            this.#audioNth = wantAudioNth;
        }
        if (this.#kind === "avp") return Promise.resolve(true);
        this.#kind = "avp";
        const at = typeof atGlobal === "number"
            ? atGlobal : this.currentTime;
        const seat = this.#locate(Math.max(0, at || 0));
        this.#drop(this.#idle);
        this.#idle = null;
        this.#idleAt = -1;
        this.#warmed = {};
        this.#cold = {};
        return this.#goto(seat.index, seat.local, this.#wantPlay);
    }

    #locate(global) {
        let index = 0;
        for (let k = 0; k < this.#parts.length; k++) {
            if (this.#parts[k].dead) continue;
            if (this.#parts[k].start <= global) index = k;
        }
        const p = this.#parts[index];
        if (!p) return { index: 0, local: 0 };
        return { index, local: (p.trim || 0) + (global - p.start) };
    }

    #nextIndex(from) {
        for (let k = from + 1; k < this.#parts.length; k++) {
            if (!this.#parts[k].dead) return k;
        }
        return -1;
    }


    #make(index, cacheBust) {
        const part = this.#parts[index];
        let node;
        if (this.#kind === "avp") {
            node = document.createElement("libmedia-video");
            node.setAttribute("playsinline", "");
            node.addEventListener("libmediastreams", (ev) => {
                this.#onStreams(node, ev.detail || []);
            });
        } else {
            node = document.createElement("video");
            node.preload = "auto";
            node.setAttribute("playsinline", "");
        }
        node.setAttribute("crossorigin", "anonymous");
        node.className = "mv-idle";
        node.dataset.part = String(index);
        this.shadowRoot.appendChild(node);
        this.#apply(node);
        node.src = cacheBust
            ? part.url + "?r=" + cacheBust
            : part.url;
        return node;
    }

    #drop(node) {
        if (!node) return;
        try { node.pause(); } catch (e) { }
        if (node.localName === "video") {
            try {
                node.removeAttribute("src");
                node.load();
            } catch (e) { }
        }
        try { node.remove(); } catch (e) { }
    }

    #apply(node) {
        try { node.volume = this.#vol; } catch (e) { }
        try { node.muted = this.#muted; } catch (e) { }
        try { node.playbackRate = this.#rate; } catch (e) { }
    }

    #ready(node) {
        return node && Number(node.readyState || 0) >= 1;
    }

    #warm(node) {
        if (node.localName === "libmedia-video" && node.prime) {
            return node.prime();
        }
        if (Number(node.readyState || 0) >= 3) {
            return Promise.resolve(true);
        }
        return new Promise((done) => {
            let settled = false;
            const stop = (ok) => {
                if (settled) return;
                settled = true;
                clearTimeout(timer);
                node.removeEventListener("canplay", good);
                node.removeEventListener("error", bad);
                done(ok);
            };
            const good = () => stop(true);
            const bad = () => stop(false);
            const timer = setTimeout(() => stop(false), 30000);
            node.addEventListener("canplay", good);
            node.addEventListener("error", bad);
        });
    }

    #settle(node, local) {
        const seek = () => {
            const now = Number(node.currentTime) || 0;
            if (local > 0.05 && Math.abs(now - local) > 0.25) {
                try { node.currentTime = local; } catch (e) { }
            }
        };
        if (this.#ready(node)) {
            seek();
            return Promise.resolve(true);
        }
        return new Promise((done) => {
            let settled = false;
            const ok = () => {
                if (settled) return;
                settled = true;
                clearTimeout(timer);
                node.removeEventListener("loadedmetadata", ok);
                node.removeEventListener("error", bad);
                seek();
                done(true);
            };
            const bad = () => {
                if (settled) return;
                settled = true;
                clearTimeout(timer);
                node.removeEventListener("loadedmetadata", ok);
                node.removeEventListener("error", bad);
                done(false);
            };
            const timer = setTimeout(bad, 45000);
            node.addEventListener("loadedmetadata", ok);
            node.addEventListener("error", bad);
        });
    }

    #promote(node, index) {
        const old = this.#live;
        this.#live = node;
        this.#i = index;
        this.nativeEl = node;
        node.className = "mv-live";
        this.#apply(node);
        if (this.#kind === "avp") {
            this.#onStreams(node, node.streams || []);
        }
        this.#onReady(node);
        if (!this.#announced) {
            this.#announced = true;
            this.dispatchEvent(new Event("durationchange"));
            this.dispatchEvent(new Event("loadedmetadata"));
            this.dispatchEvent(new Event("loadeddata"));
            this.dispatchEvent(new Event("canplay"));
        }
        if (this.#wantPlay && node.paused) this.#start();
        if (old && old !== node) this.#retire(old);
        this.dispatchEvent(new Event("timeupdate"));
    }

    #retire(old) {
        try { old.muted = true; } catch (e) { }
        try { old.pause(); } catch (e) { }
        this.#retiring.add(old);
        setTimeout(() => {
            this.#retiring.delete(old);
            this.#drop(old);
        }, RETIRE_DELAY);
    }

    #goto(index, local, play) {
        const part = this.#parts[index];
        if (!part) return Promise.resolve(false);
        if (this.#busy) {
            this.#queued = { index, local, play };
            return Promise.resolve(false);
        }
        this.#busy = true;
        return this.#swap(index, local, play).then(
            (ok) => { this.#busy = false; return this.#drain(ok); },
            (e) => { this.#busy = false; this.#drain(false); throw e; }
        );
    }

    #drain(ok) {
        const q = this.#queued;
        this.#queued = null;
        if (!q) return ok;
        return this.#goto(q.index, q.local, q.play);
    }

    #swap(index, local, play) {
        if (this.#idle && this.#idleAt === index) {
            const node = this.#idle;
            this.#idle = null;
            this.#idleAt = -1;
            return this.#settle(node, local).then((ok) => {
                if (!ok) {
                    this.#drop(node);
                    return this.#fail(index, local, play);
                }
                this.#promote(node, index);
                if (play) this.#start();
                return true;
            });
        }
        this.#drop(this.#idle);
        this.#idle = null;
        this.#idleAt = -1;
        const node = this.#make(index, this.#retried[index]);
        return this.#settle(node, local).then((ok) => {
            if (!ok) {
                this.#drop(node);
                return this.#fail(index, local, play);
            }
            this.#promote(node, index);
            if (play) this.#start();
            return true;
        });
    }

    #start() {
        if (!this.#live) return;
        this.#wantPlay = true;
        try {
            const done = this.#live.play();
            if (done && done.catch) done.catch(() => { });
        } catch (e) { }
    }

    #notice(text) {
        this.dispatchEvent(new CustomEvent("mergednotice", {
            detail: text, bubbles: true, composed: true
        }));
    }

    #fail(index, local, play) {
        if (!this.#retried[index]) {
            this.#retried[index] = Date.now();
            return this.#swap(index, local, play);
        }
        if (this.#kind === "native" && !this.#fellBack) {
            this.#fellBack = true;
            this.#kind = "avp";
            this.#retried = {};
            this.#notice("Switching to the advanced decoder");
            return this.#swap(index, local, play);
        }
        this.#parts[index].dead = true;
        this.#recount();
        this.#notice("Part " + (index + 1)
            + " could not be loaded, skipping it");
        const next = this.#nextIndex(index);
        if (next < 0) {
            if (this.#parts.every((p) => p.dead)) {
                this.dispatchEvent(new Event("error"));
            } else {
                this.dispatchEvent(new Event("ended"));
            }
            return Promise.resolve(false);
        }
        this.dispatchEvent(new Event("durationchange"));
        return this.#swap(next, this.#parts[next].trim || 0, play);
    }


    #span(index) {
        const part = this.#parts[index];
        if (!part) return 0;
        if (index === this.#i && this.#live) {
            const live = Number(this.#live.duration);
            if (isFinite(live) && live > 0) return live;
        }
        return part.dur || 0;
    }

    #preload() {
        if (this.#idle || this.#busy || !this.#live) return;
        if (document.visibilityState !== "visible") return;
        const conn = navigator.connection;
        if (conn && conn.saveData) return;
        const next = this.#nextIndex(this.#i);
        if (next < 0) return;
        const chilled = this.#cold[next] || 0;
        if (chilled && Date.now() - chilled < PRELOAD_COOLDOWN) return;
        const span = this.#span(this.#i);
        if (!isFinite(span) || span <= 0) return;
        const at = Number(this.#live.currentTime) || 0;
        if (span - at > PRELOAD_LEAD) return;
        const node = this.#make(next, this.#retried[next]);
        try { node.muted = true; } catch (e) { }
        this.#idle = node;
        this.#idleAt = next;
        this.#warmed[next] = false;
        this.dispatchEvent(new CustomEvent("mergedpreload", {
            detail: next, bubbles: true, composed: true
        }));
        this.#settle(node, this.#parts[next].trim || 0)
            .then((ok) => {
                if (this.#idle !== node) return false;
                if (!ok) return false;
                this.#restoreAudio(node);
                return this.#warm(node);
            })
            .then((ok) => {
                if (this.#idle !== node) return;
                if (ok) {
                    this.#warmed[next] = true;
                    return;
                }
                this.#cold[next] = Date.now();
                this.#drop(node);
                this.#idle = null;
                this.#idleAt = -1;
            });
    }

    #handoff() {
        if (this.#busy || !this.#live || this.#live.paused) return;
        const next = this.#nextIndex(this.#i);
        if (next < 0) return;
        if (!this.#idle || this.#idleAt !== next) return;
        if (!this.#warmed[next]) return;
        if (!(this.#parts[next].trim > 0)) return;
        const span = this.#span(this.#i);
        if (!isFinite(span) || span <= 0) return;
        const at = Number(this.#live.currentTime) || 0;
        if (span - at > SWITCH_LEAD) return;
        this.#goto(next, this.#parts[next].trim || 0, true);
    }

    #onEnded() {
        const next = this.#nextIndex(this.#i);
        if (next < 0) {
            this.dispatchEvent(new Event("ended"));
            return;
        }
        this.#goto(next, this.#parts[next].trim || 0, true);
    }

    #onReady(node) {
        if (node !== this.#live) return;
        const part = this.#parts[this.#i];
        if (!part) return;
        const found = Number(node.duration);
        if (!isFinite(found) || found <= 0) return;
        if (Math.abs(found - part.dur) <= 0.5) return;
        part.dur = found;
        this.#recount();
        this.dispatchEvent(new Event("durationchange"));
    }

    #onStreams(node, list) {
        if (node !== this.#live) return;
        if (!list || !list.length) return;
        this.#streams = list;
        this.#restoreAudio(node);
        this.dispatchEvent(new CustomEvent("libmediastreams", {
            detail: list, bubbles: true
        }));
    }

    #restoreAudio(node) {
        if (this.#audioNth === null) return;
        const list = (node.streams || []).filter(
            (t) => t && t.mediaType === "audio");
        const pick = list[this.#audioNth];
        if (pick && node.selectAudio) {
            try { node.selectAudio(pick.id); } catch (e) { }
        }
    }

    handleEvent(ev) {
        if (ev.target !== this.nativeEl) return;
        const type = ev.type;
        if (type === "ended") { this.#onEnded(); return; }
        if (type === "timeupdate") {
            this.#preload();
            this.#handoff();
        }
        if (type === "loadedmetadata") {
            this.#onReady(ev.target);
            return;
        }
        if (type === "loadeddata" || type === "canplay") return;
        if (type === "error") {
            if (this.#busy) return;
            const why = ev.target.error;
            const code = why ? Number(why.code) : 0;
            if ((code === 3 || code === 4)
                && this.#kind === "native") {
                this.#fellBack = true;
                this.#reloads = {};
                this.#retried = {};
                this.#notice("Switching to the advanced decoder");
                Promise.resolve(this.useAdvanced(this.currentTime))
                    .catch(() => { });
                return;
            }
            const tries = this.#reloads[this.#i] || 0;
            if (tries >= MAX_RELOADS) {
                super.handleEvent(ev);
                return;
            }
            this.#reloads[this.#i] = tries + 1;
            this.#retried[this.#i] = Date.now();
            this.#goto(this.#i, this.#localNow(), this.#wantPlay);
            return;
        }
        if (MERGE_NOISE.indexOf(type) !== -1) return;
        super.handleEvent(ev);
    }

    #localNow() {
        const part = this.#parts[this.#i];
        if (!part || !this.#live) return 0;
        return Number(this.#live.currentTime) || part.trim || 0;
    }


    get parts() { return this.#parts; }
    get partIndex() { return this.#i; }
    get audioIndex() { return this.#audioNth; }
    get streams() {
        return this.#live && this.#live.streams
            ? this.#live.streams : this.#streams;
    }

    get duration() { return this.#total || NaN; }

    get currentTime() {
        const part = this.#parts[this.#i];
        if (!part || !this.#live) return 0;
        const at = Number(this.#live.currentTime) || 0;
        return part.start + Math.max(0, at - (part.trim || 0));
    }

    set currentTime(value) {
        const want = Number(value);
        if (!isFinite(want) || want < 0) return;
        const cap = Math.max(0, this.#total - 0.25);
        const seat = this.#locate(Math.min(want, cap));
        if (seat.index === this.#i && this.#live) {
            try { this.#live.currentTime = seat.local; } catch (e) { }
            return;
        }
        this.#goto(seat.index, seat.local,
            this.#wantPlay || (this.#live && !this.#live.paused));
    }

    get ended() {
        return this.#nextIndex(this.#i) < 0 && !!this.#live
            && !!this.#live.ended;
    }

    get paused() { return this.#live ? !!this.#live.paused : true; }
    get seeking() { return this.#live ? !!this.#live.seeking : false; }
    get readyState() {
        return this.#live ? Number(this.#live.readyState || 0) : 0;
    }
    get error() { return this.#live ? this.#live.error : null; }
    get videoWidth() { return this.#live ? this.#live.videoWidth : 0; }
    get videoHeight() { return this.#live ? this.#live.videoHeight : 0; }

    get seekable() {
        const self = this;
        return {
            get length() { return self.#total > 0 ? 1 : 0; },
            start: function () { return 0; },
            end: function () { return self.#total; }
        };
    }

    get buffered() {
        const part = this.#parts[this.#i];
        const live = this.#live;
        const shift = part ? part.start - (part.trim || 0) : 0;
        const rng = live && live.buffered ? live.buffered : null;
        const count = rng ? rng.length : 0;
        const self = this;
        return {
            get length() { return count; },
            start: function (n) {
                return Math.max(0, rng.start(n) + shift);
            },
            end: function (n) {
                return Math.min(self.#total, rng.end(n) + shift);
            }
        };
    }

    play() {
        this.#wantPlay = true;
        if (!this.#live || this.#busy) return Promise.resolve();
        try {
            const done = this.#live.play();
            return done && done.then ? done : Promise.resolve();
        } catch (e) {
            return Promise.resolve();
        }
    }

    pause() {
        this.#wantPlay = false;
        if (this.#live) {
            try { this.#live.pause(); } catch (e) { }
        }
    }

    load() { }

    get volume() { return this.#vol; }
    set volume(value) {
        this.#vol = Math.max(0, Math.min(1, Number(value)));
        if (this.#live) {
            try { this.#live.volume = this.#vol; } catch (e) { }
        }
    }

    get muted() { return this.#muted; }
    set muted(value) {
        this.#muted = !!value;
        if (this.#live) {
            try { this.#live.muted = this.#muted; } catch (e) { }
        }
    }

    get playbackRate() { return this.#rate; }
    set playbackRate(value) {
        this.#rate = Number(value) || 1;
        if (this.#live) {
            try { this.#live.playbackRate = this.#rate; } catch (e) { }
        }
        if (this.#idle) {
            try { this.#idle.playbackRate = this.#rate; } catch (e) { }
        }
    }

    selectAudio(id) {
        const list = (this.streams || []).filter(
            (t) => t && t.mediaType === "audio");
        const at = list.findIndex((t) => t.id === id);
        if (at >= 0) this.#audioNth = at;
        if (this.#live && this.#live.selectAudio) {
            return Promise.resolve(this.#live.selectAudio(id));
        }
        return Promise.resolve();
    }

    selectSubtitle(id) {
        if (this.#live && this.#live.selectSubtitle) {
            return Promise.resolve(this.#live.selectSubtitle(id));
        }
        return Promise.resolve();
    }
}

if (!customElements.get("merged-video")) {
    customElements.define("merged-video", MergedVideoElement);
}
