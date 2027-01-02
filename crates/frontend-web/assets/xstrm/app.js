// The player page around the video. `store`, `prefs`: saved settings; `stall`, `fatal`: messages over the player;
// `buildApps`: links to external players; `parseVtt`, `fetchSubs`, `paintCue`: subtitles; `lm...`, `startLibmedia`:
// the fallback decoder and its tracks; `wireResume`: the saved position; `wireNav`: previous and next; `bootMerged`:
// a video in parts; `start`: loads everything.

(function () {
    "use strict";

    var STREAM_BASE = document.querySelector('meta[name="stream-base"]').content || location.origin;
    var BRAND = document.querySelector('meta[name="brand"]').content;

    var TOKEN = (location.pathname.split("/").filter(Boolean).pop() || "");
    var STREAM = STREAM_BASE + "/stream/" + encodeURIComponent(TOKEN);
    var DIRECT = STREAM_BASE + "/dl/" + encodeURIComponent(TOKEN);
    var POSTER = location.origin + "/poster/" + encodeURIComponent(TOKEN);
    var POS_KEY = "wzx:pos:" + TOKEN;
    var PREF_KEY = "wzx:prefs";

    var el = function (id) { return document.getElementById(id); };
    var vid = el("player");
    var FILE = "Video";
    var MIME = "";

    var MERGE = null;
    var TRACK_TOKEN = TOKEN;
    var APP_SRC = STREAM;

    function store(k, v) { try { localStorage.setItem(k, v); } catch (e) { } }
    function load(k) { try { return localStorage.getItem(k); } catch (e) { return null; } }
    function prefs() { try { return JSON.parse(load(PREF_KEY) || "{}"); } catch (e) { return {}; } }
    function savePrefs(p) { store(PREF_KEY, JSON.stringify(p)); }

    function toast(text) {
        var t = el("toast");
        t.textContent = text;
        t.classList.add("show");
        setTimeout(function () { t.classList.remove("show"); }, 1900);
    }

    function bytes(n) {
        if (!n) return "unknown size";
        var u = ["B", "KB", "MB", "GB", "TB"], i = 0, v = n;
        while (v >= 1024 && i < u.length - 1) { v /= 1024; i++; }
        return (i === 0 ? v : v.toFixed(v < 10 ? 2 : 1)) + " " + u[i];
    }

    function clock(s) {
        if (!isFinite(s) || s <= 0) return "";
        s = Math.floor(s);
        var h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), q = s % 60;
        var pad = function (x) { return x < 10 ? "0" + x : "" + x; };
        return (h ? h + ":" + pad(m) : "" + m) + ":" + pad(q);
    }

    function stall(head, body) {
        var box = el("stallText");
        box.innerHTML = "";
        var b = document.createElement("b");
        b.textContent = head;
        box.appendChild(b);
        box.appendChild(document.createTextNode(body));
        el("frame").classList.add("stalled");
    }

    function clearStall() {
        el("frame").classList.remove("stalled");
    }

    function fatal(head, body) {
        var box = document.createElement("div");
        box.className = "err";
        var h = document.createElement("h2");
        h.textContent = head;
        var p = document.createElement("p");
        p.textContent = body;
        var a = document.createElement("a");
        a.className = "btn primary";
        a.href = "/";
        a.textContent = "Back to " + BRAND;
        box.appendChild(h);
        box.appendChild(p);
        box.appendChild(a);
        el("root").replaceChildren(box);
    }

    function detectOS() {
        var ua = navigator.userAgent || "";
        if (/android/i.test(ua)) return "android";
        if (/iPad|iPhone|iPod/.test(ua)) return "ios";
        if (/Macintosh/.test(ua) && (navigator.maxTouchPoints || 0) > 1) return "ios";
        if (/Macintosh|Mac OS X/.test(ua)) return "mac";
        return "desktop";
    }

    var CHEV = '<svg viewBox="0 0 24 24" aria-hidden="true">' +
        '<path d="M7 10l5 5 5-5z"/></svg>';

    function dropdown(host, label, groups, current, onPick, alignRight) {
        host.innerHTML = "";
        host.classList.add("show");
        if (alignRight) host.classList.add("right");

        var btn = document.createElement("button");
        btn.type = "button";
        btn.className = "dd-btn";
        btn.setAttribute("aria-haspopup", "listbox");
        btn.setAttribute("aria-expanded", "false");
        var lab = document.createElement("em");
        lab.textContent = label;
        var val = document.createElement("b");
        btn.appendChild(lab);
        btn.appendChild(val);
        btn.insertAdjacentHTML("beforeend", CHEV);

        var panel = document.createElement("div");
        panel.className = "dd-panel";
        panel.setAttribute("role", "listbox");

        function setLabel(t) { val.textContent = t; }

        groups.forEach(function (g) {
            if (g.label) {
                var h = document.createElement("div");
                h.className = "dd-group";
                h.textContent = g.label;
                panel.appendChild(h);
            }
            g.items.forEach(function (it) {
                var b = document.createElement("button");
                b.type = "button";
                b.className = "dd-item";
                b.setAttribute("role", "option");
                b.textContent = it.label;
                if (Array.isArray(current)
                ? current.indexOf(it.value) !== -1
                : it.value === current) {
                    b.setAttribute("aria-selected", "true");
                    setLabel(it.label);
                }
                b.onclick = function () {
                    close();
                    var sel = panel.querySelectorAll('[aria-selected="true"]');
                    Array.prototype.forEach.call(sel, function (n) {
                        n.removeAttribute("aria-selected");
                    });
                    if (it.sticky !== false) {
                        b.setAttribute("aria-selected", "true");
                        setLabel(it.label);
                    }
                    onPick(it);
                };
                panel.appendChild(b);
            });
        });

        function open() {
            host.classList.add("open");
            btn.setAttribute("aria-expanded", "true");
            host.classList.toggle("down",
                host.getBoundingClientRect().top < 300);
            document.addEventListener("pointerdown", away, true);
            document.addEventListener("keydown", esc, true);
        }
        function close() {
            host.classList.remove("open");
            btn.setAttribute("aria-expanded", "false");
            document.removeEventListener("pointerdown", away, true);
            document.removeEventListener("keydown", esc, true);
        }
        function away(e) { if (!host.contains(e.target)) close(); }
        function esc(e) { if (e.key === "Escape") { close(); btn.focus(); } }

        btn.onclick = function () {
            if (host.classList.contains("open")) close(); else open();
        };

        host.appendChild(btn);
        host.appendChild(panel);
        return { setLabel: setLabel };
    }

    function m3u() {
        if (MERGE) {
            return location.origin + "/m3u/" + encodeURIComponent(TOKEN);
        }
        var text = "#EXTM3U\n#EXTINF:-1," + FILE + "\n" + STREAM + "\n";
        return "data:audio/x-mpegurl;charset=utf-8," + encodeURIComponent(text);
    }

    function intent(pkg) {
        return "intent:" + APP_SRC + "#Intent;package=" + pkg +
            ";type=video/*;S.title=" + encodeURIComponent(FILE) + ";end";
    }

    function catalogue() {
        var enc = encodeURIComponent(APP_SRC);
        return {
            android: [
                ["VLC", intent("org.videolan.vlc")],
                ["MX Player", intent("com.mxtech.videoplayer.ad")],
                ["MX Player Pro", intent("com.mxtech.videoplayer.pro")],
                ["nPlayer", intent("com.newin.nplayer.pro")],
                ["Just Player", intent("com.brouken.player")],
                ["Kodi", intent("org.xbmc.kodi")],
                ["Web Video Cast", intent("com.instantbits.cast.webvideo")],
                ["Any player", "intent:" + APP_SRC + "#Intent;type=video/*;end"]
            ],
            ios: [
                ["Infuse", "infuse://x-callback-url/play?url=" + enc],
                ["VLC", "vlc-x-callback://x-callback-url/stream?url=" + enc],
                ["nPlayer", "nplayer-" + APP_SRC],
                ["Outplayer", "outplayer://" + APP_SRC],
                ["SenPlayer", "senplayer://x-callback-url/play?url=" + enc],
                ["VidHub", "open-vidhub://x-callback-url/open?url=" + enc],
                ["KMPlayer", "kmplayer://" + APP_SRC],
                ["PlayerXtreme", "playerxtreme://" + APP_SRC]
            ],
            mac: [
                ["IINA", "iina://weblink?url=" + enc],
                ["VLC", "vlc://" + APP_SRC],
                ["Infuse", "infuse://x-callback-url/play?url=" + enc],
                ["nPlayer", "nplayer-" + APP_SRC],
                ["VidHub", "open-vidhub://x-callback-url/open?url=" + enc],
                ["Playlist file", m3u()]
            ],
            desktop: [
                ["VLC", "vlc://" + APP_SRC],
                ["PotPlayer", "potplayer://" + APP_SRC],
                ["MPC-HC", "mpc-hc://" + APP_SRC],
                ["Kodi", "kodi://" + APP_SRC],
                ["Playlist file", m3u()]
            ]
        };
    }

    var OS_LABEL = {
        android: "Android",
        ios: "iOS / iPadOS",
        mac: "macOS",
        desktop: "Windows / Linux"
    };

    function buildApps() {
        var cat = catalogue();
        var here = detectOS();
        var order = [here].concat(["android", "ios", "mac", "desktop"].filter(
            function (k) { return k !== here; }));
        var groups = order.map(function (k) {
            return {
                label: OS_LABEL[k],
                items: cat[k].map(function (p) {
                    return {
                        label: p[0], value: p[1],
                        file: p[0] === "Playlist file", sticky: false
                    };
                })
            };
        });
        dropdown(el("appDd"), "Open in", groups, null, function (it) {
            if (it.file) {
                var a = document.createElement("a");
                a.href = it.value;
                a.download = FILE + ".m3u";
                document.body.appendChild(a);
                a.click();
                a.remove();
            } else {
                window.location.href = it.value;
            }
        }, true);
        el("appDd").querySelector(".dd-btn b").textContent = "an app";
    }

    var cues = [];
    var cueAt = -2;
    var subTimer = null;
    var subTrack = "-1";
    var cueStore = {};
    var subDone = {};
    var subPart = -1;
    var subsBox = el("subs");
    var subsLine = el("subsText");
    var subsHome = null;
    var subsStyle = null;

    var SUBS_CSS = ".subs{position:absolute;left:0;right:0;"
        + "bottom:var(--sub-pos,8%);display:none;justify-content:center;"
        + "padding:0 6%;pointer-events:none;z-index:2147483647}"
        + ".subs.on{display:flex}"
        + ".subs span{font-family:var(--font);font-weight:600;"
        + "font-size:var(--sub-size,1.4rem);line-height:1.35;"
        + "letter-spacing:.01em;color:#fff;text-align:center;"
        + "background:rgba(0,0,0,.62);padding:.16em .5em;"
        + "border-radius:.3em;text-shadow:0 2px 6px rgba(0,0,0,.9);"
        + "white-space:pre-wrap}";

    function fullscreenRoot() {
        return document.fullscreenElement
            || document.webkitFullscreenElement
            || null;
    }

    function relocateSubs() {
        var root = fullscreenRoot();
        if (root && root !== document.documentElement
            && !root.contains(subsBox)) {
            if (!subsHome) subsHome = subsBox.parentNode;
            if (!subsStyle) {
                subsStyle = document.createElement("style");
                subsStyle.textContent = SUBS_CSS;
            }
            root.appendChild(subsStyle);
            root.appendChild(subsBox);
        } else if (!root && subsHome
            && subsBox.parentNode !== subsHome) {
            if (subsStyle && subsStyle.parentNode) subsStyle.remove();
            subsHome.appendChild(subsBox);
        }
    }

    document.addEventListener("fullscreenchange", relocateSubs);
    document.addEventListener("webkitfullscreenchange", relocateSubs);

    var SUB_SIZES = [["Small", "1.05rem"], ["Medium", "1.4rem"],
        ["Large", "1.85rem"], ["Huge", "2.4rem"]];
    var SUB_POS = [["Bottom", "3%"], ["Low", "8%"],
        ["Raised", "15%"], ["High", "23%"]];

    function subStyle() {
        var p = prefs();
        return {
            size: p.subSize || "1.4rem",
            pos: p.subPos || "8%"
        };
    }

    function applySubStyle() {
        var st = subStyle();
        var r = document.documentElement.style;
        r.setProperty("--sub-size", st.size);
        r.setProperty("--sub-pos", st.pos);
    }

    function stamp(txt) {
        var bits = txt.trim().split(":");
        var out = 0;
        for (var i = 0; i < bits.length; i++) {
            out = out * 60 + parseFloat(bits[i].replace(",", "."));
        }
        return isFinite(out) ? out : 0;
    }

    function parseVtt(text) {
        var lines = text.replace(/\r/g, "").split("\n");
        var out = [];
        var i = 0;
        while (i < lines.length) {
            var line = lines[i++];
            if (line.indexOf("-->") === -1) continue;
            var half = line.split("-->");
            var from = stamp(half[0]);
            var to = stamp(half[1].trim().split(/\s+/)[0]);
            var buf = [];
            while (i < lines.length && lines[i].trim() !== "") {
                buf.push(lines[i++]);
            }
            if (to > from) {
                out.push({
                    s: from, e: to,
                    t: buf.join("\n").replace(/<[^>]*>/g, "")
                });
            }
        }
        out.sort(function (a, b) { return a.s - b.s; });
        return out;
    }

    function subUrl(token, idx) {
        return "/subs/" + encodeURIComponent(token) + "/"
            + encodeURIComponent(idx) + ".vtt";
    }

    function fetchSubs(token, idx) {
        return fetch(subUrl(token, idx), { cache: "force-cache" })
            .then(function (r) {
                if (!r.ok) throw new Error("vtt " + r.status);
                return r.text();
            })
            .then(parseVtt);
    }

    function ensurePartSubs(index) {
        if (!MERGE || subTrack === "-1") return;
        var part = (vid.parts || [])[index];
        if (!part) return;
        var key = subTrack + ":" + index;
        if (subDone[key]) return;
        subDone[key] = true;
        var track = subTrack;
        fetchSubs(part.token, track).then(function (found) {
            if (track !== subTrack) {
                subDone[key] = false;
                return;
            }
            if (!found.length) return;
            var shift = part.start - (part.trim || 0);
            for (var i = 0; i < found.length; i++) {
                cues.push({
                    s: found[i].s + shift,
                    e: found[i].e + shift,
                    t: found[i].t
                });
            }
            cues.sort(function (a, b) { return a.s - b.s; });
            cueStore[track] = cues;
            cueAt = -2;
        }).catch(function (e) {
            subDone[key] = false;
            lmErr(e);
        });
    }

    function paintCue() {
        if (!vid) return;
        if (MERGE) {
            var now = vid.partIndex || 0;
            if (now !== subPart) {
                subPart = now;
                ensurePartSubs(now);
            }
        }
        var t = vid.currentTime || 0;
        var lo = 0, hi = cues.length - 1, hit = -1;
        while (lo <= hi) {
            var mid = (lo + hi) >> 1;
            if (t < cues[mid].s) hi = mid - 1;
            else if (t > cues[mid].e) lo = mid + 1;
            else { hit = mid; break; }
        }
        if (hit === cueAt) return;
        cueAt = hit;
        if (hit === -1) {
            subsBox.classList.remove("on");
            subsLine.textContent = "";
        } else {
            subsLine.textContent = cues[hit].t;
            subsBox.classList.add("on");
        }
    }

    function stopSubs() {
        if (subTimer) clearInterval(subTimer);
        subTimer = null;
        cues = [];
        cueAt = -2;
        subPart = -1;
        subsBox.classList.remove("on");
        subsLine.textContent = "";
    }

    function setSubtitleTrack(value, label) {
        subTrack = String(value);
        stopSubs();
        if (subTrack === "-1") {
            toast("Subtitles off");
            return;
        }
        var held = cueStore[subTrack];
        if (MERGE) {
            cues = held || [];
            applySubStyle();
            if (!held) {
                toast("Extracting subtitles, this can take a moment");
            }
            ensurePartSubs(vid.partIndex || 0);
            subPart = vid.partIndex || 0;
            subTimer = setInterval(paintCue, 200);
            paintCue();
            if (held) toast((label || "Subtitles") + " on");
            return;
        }
        if (held) {
            cues = held;
            applySubStyle();
            subTimer = setInterval(paintCue, 200);
            paintCue();
            toast((label || "Subtitles") + " on");
            return;
        }
        toast("Extracting subtitles, this can take a moment");
        fetchSubs(TOKEN, subTrack)
            .then(function (found) {
                if (subTrack === "-1") return;
                cues = found;
                if (!cues.length) {
                    toast("That subtitle track is empty");
                    return;
                }
                cueStore[subTrack] = cues;
                applySubStyle();
                subTimer = setInterval(paintCue, 200);
                paintCue();
                toast((label || "Subtitles") + " on");
            })
            .catch(function (e) {
                lmErr(e);
                toast("Could not load that subtitle track");
            });
    }

    function buildSubStyleMenu() {
        var st = subStyle();
        dropdown(el("subCfgDd"), "Text", [
            { label: "Size", items: SUB_SIZES.map(function (x) {
                return { label: x[0], value: "s:" + x[1] };
            }) },
            { label: "Position", items: SUB_POS.map(function (x) {
                return { label: x[0], value: "p:" + x[1] };
            }) }
        ], ["s:" + st.size, "p:" + st.pos], function (it) {
            var q = prefs();
            if (it.value.charAt(0) === "s") q.subSize = it.value.slice(2);
            else q.subPos = it.value.slice(2);
            savePrefs(q);
            applySubStyle();
            buildSubStyleMenu();
        });
        el("subCfgDd").querySelector(".dd-btn b").textContent = "Style";
    }

    function buildSubMenu() {
        var list = (probeInfo && probeInfo.subtitle) || [];
        if (!list.length) return;
        var items = [{ label: "Off", value: "-1" }].concat(
            list.map(function (t, i) {
                return {
                    label: t.title || ("Track " + (i + 1)),
                    value: String(t.index)
                };
            }));
        dropdown(el("subDd"), "Subs", [{ items: items }], subTrack,
            function (it) {
                setSubtitleTrack(it.value, it.label);
                buildSubMenu();
            });
        buildSubStyleMenu();
    }

    var lmEl = null;
    var lmStreams = [];
    var probeInfo = null;
    var lmCurAudio = null;

    function lmErr(e) {
        try { console.error("[wzx] libmedia", e); } catch (x) { }
    }

    function lmLog(m, extra) {
        try {
            if (extra === undefined) console.info("[wzx] " + m);
            else console.info("[wzx] " + m, extra);
        } catch (x) { }
    }

    var LM_KIND = { video: [0, "Video"], audio: [1, "Audio"],
        subtitle: [3, "Subtitle"] };

    function lmByType(kind) {
        var want = LM_KIND[kind] || [];
        return lmStreams.filter(function (t) {
            return want.indexOf(t.mediaType) !== -1;
        });
    }

    function lmLabel(t, i, kind) {
        var probe = probeInfo && probeInfo[kind];
        if (probe && probe[i] && probe[i].title) return probe[i].title;
        var m = t.metadata || {};
        var bits = [];
        if (m.title) bits.push(m.title);
        if (m.language) bits.push(m.language);
        return bits.length ? bits.join(" \u00b7 ") : "Track " + (i + 1);
    }

    function lmSwitchAudio(id, label) {
        return Promise.resolve(lmEl.selectAudio(id))
            .then(function () {
                lmCurAudio = id;
                lmRebuildMenus();
                lmLog("selectAudio resolved id=" + id);
                if (label) toast("Switched to " + label);
            })
            .catch(function (e) {
                lmErr(e);
                toast("That audio track could not be decoded");
            });
    }

    function lmRebuildMenus() {
        var auds = lmByType("audio"), subs = lmByType("subtitle");
        if (auds.length > 1) {
            if (lmCurAudio === null) lmCurAudio = auds[0].id;
            if (MERGE && typeof vid.audioIndex === "number"
                && auds[vid.audioIndex]) {
                lmCurAudio = auds[vid.audioIndex].id;
            }
            dropdown(el("audDd"), "Audio",
                [{ items: auds.map(function (t, i) {
                    return { label: lmLabel(t, i, "audio"),
                        value: String(t.id) };
                }) }],
                String(lmCurAudio),
                function (it) {
                    lmSwitchAudio(Number(it.value), it.label);
                });
        }
        buildSubMenu();
    }

    function startLibmedia(atSec, wantAudioNth) {
        if (MERGE) {
            lmEl = vid;
            return Promise.resolve(
                vid.useAdvanced(atSec, wantAudioNth)
            ).then(function () { return true; })
                .catch(function (e) { lmErr(e); return false; });
        }
        var gesture = typeof wantAudioNth === "number";
        if (lmEl) {
            if (typeof wantAudioNth === "number") {
                var have = lmByType("audio");
                if (have[wantAudioNth]) {
                    lmSwitchAudio(have[wantAudioNth].id);
                }
            }
            return Promise.resolve(true);
        }
        lmLog("swapping in libmedia-video at=" + atSec);
        return customElements.whenDefined("libmedia-video").then(function () {
            var skin = vid.parentNode;
            lmEl = document.createElement("libmedia-video");
            lmEl.setAttribute("playsinline", "");
            lmEl.setAttribute("crossorigin", "anonymous");

            lmEl.addEventListener("libmediastreams", function (ev) {
                lmStreams = ev.detail || [];
                lmLog("streams", lmStreams.map(function (t) {
                    return { id: t.id, mediaType: t.mediaType };
                }));
                lmRebuildMenus();
                el("loading").classList.add("gone");
                clearStall();
                var chain = Promise.resolve();
                if (gesture) {
                    chain = chain.then(function () { return lmEl.play(); });
                }
                if (atSec > 1) {
                    chain = chain.then(function () {
                        lmEl.currentTime = atSec;
                    });
                }
                if (typeof wantAudioNth === "number") {
                    chain = chain.then(function () {
                        var pick = lmByType("audio");
                        if (pick[wantAudioNth]) {
                            return lmSwitchAudio(pick[wantAudioNth].id);
                        }
                    });
                }
                chain.catch(lmErr);
            });
            lmEl.addEventListener("error", function () {
                el("loading").classList.add("gone");
                stall("Cannot play this file",
                    "The decoder could not handle it. Download the file, "
                    + "or open it in an app below.");
            });

            try { vid.pause(); } catch (e) { }
            vid.removeAttribute("src");
            try { vid.load(); } catch (e) { }
            skin.replaceChild(lmEl, vid);
            vid = lmEl;
            bindMedia(lmEl, false);

            el("loading").classList.remove("gone");
            el("loadingText").textContent = "Starting the advanced decoder";
            lmEl.src = STREAM;
            return true;
        }).catch(function (e) {
            lmErr(e);
            lmEl = null;
            stall("Cannot play this file",
                "The advanced decoder is unavailable. Download the file, "
                + "or open it in an app below.");
            return false;
        });
    }

    function applyTracks(info) {
        probeInfo = info || null;
        if (lmEl) {
            lmRebuildMenus();
            return;
        }
        var auds = (info && info.audio) || [];
        var subs = (info && info.subtitle) || [];
        lmLog("probe: " + auds.length + " audio, " + subs.length + " subtitle");

        var codec = auds.length ? auds[0].codec || "" : "";
        if (codec && !/^(aac|mp3|opus|vorbis|flac|pcm_)/.test(codec)) {
            lmLog("native plays " + codec + " silently, decoding directly");
            customElements.whenDefined(MERGE ? "merged-video" : "libmedia-video")
                .then(function () {
                    if (lmEl || (MERGE && !vid.useAdvanced)) return;
                    startLibmedia(Math.max(0, vid.currentTime || 0));
                }).catch(lmErr);
        }

        if (auds.length > 1) {
            dropdown(el("audDd"), "Audio",
                [{ items: auds.map(function (t, i) {
                    return { label: t.title, value: String(i) };
                }) }],
                "0",
                function (it) {
                    startLibmedia(Math.max(0, vid.currentTime || 0),
                        Number(it.value));
                });
        }

        buildSubMenu();
    }

    function loadTracks() {
        fetch("/api/tracks/" + encodeURIComponent(TRACK_TOKEN))
            .then(function (r) { return r.ok ? r.json() : null; })
            .then(function (t) { if (t) applyTracks(t); })
            .catch(function () { });
    }

    function wireResume(m) {
        m = m || vid;
        var saved = parseFloat(load(POS_KEY) || "0");
        var dur = m.duration;
        if (saved > 30 && isFinite(dur) && saved < dur - 30) {
            el("resumeText").textContent = "Stopped at " + clock(saved);
            el("resume").classList.add("show");
            el("resumeGo").onclick = function () {
                m.currentTime = saved;
                el("resume").classList.remove("show");
                m.play();
            };
            el("resumeNo").onclick = function () {
                store(POS_KEY, "0");
                el("resume").classList.remove("show");
            };
        }
        var last = 0;
        m.addEventListener("timeupdate", function () {
            var now = m.currentTime;
            if (Math.abs(now - last) < 5) return;
            last = now;
            store(POS_KEY, String(now));
        });
        m.addEventListener("ended", function () { store(POS_KEY, "0"); });
    }

    function addMeta(text) {
        var box = el("meta");
        if (box.children.length) box.appendChild(document.createElement("i"));
        var s = document.createElement("span");
        s.textContent = text;
        box.appendChild(s);
    }

    var metaShown = false;
    var resumeOn = null;

    function bindMedia(m, watchNative) {
        var p = prefs();
        if (typeof p.volume === "number") m.volume = p.volume;
        if (p.muted) m.muted = true;
        if (typeof p.rate === "number" && p.rate > 0) m.playbackRate = p.rate;

        m.addEventListener("volumechange", function () {
            var q = prefs();
            q.volume = m.volume;
            q.muted = m.muted;
            savePrefs(q);
        });
        m.addEventListener("ratechange", function () {
            var q = prefs();
            q.rate = m.playbackRate;
            savePrefs(q);
        });
        m.addEventListener("loadedmetadata", function () {
            el("loading").classList.add("gone");
            if (!metaShown) {
                metaShown = true;
                if (isFinite(m.duration) && m.duration > 0) {
                    addMeta(clock(m.duration));
                }
            }
            if (resumeOn !== m) {
                resumeOn = m;
                wireResume(m);
            }
        });
        m.addEventListener("playing", clearStall);
        m.addEventListener("playing", dropArt);
        m.addEventListener("loadstart", clearStall);

        if (watchNative) {
            m.addEventListener("loadeddata", function () {
                if (!m.videoWidth && !m.videoHeight) {
                    startLibmedia(Math.max(0, m.currentTime || 0));
                }
            });
        }
    }

    function nativeHopeless() {
        if (!MIME) return false;
        try {
            return document.createElement("video")
                .canPlayType(MIME) === "";
        } catch (e) {
            return false;
        }
    }

    function warmDecoder() {
        customElements.whenDefined("libmedia-video").then(function () {
            var maker = customElements.get("libmedia-video");
            if (maker && maker.preload) maker.preload();
        }).catch(lmErr);
    }

    function dropArt() {
        document.documentElement.style.removeProperty("--art");
    }

    function showArt() {
        var probe = new Image();
        probe.onload = function () {
            if (vid && !vid.paused) return;
            document.documentElement.style.setProperty(
                "--art", 'url("' + POSTER + '")');
            if (vid && vid.tagName.toLowerCase() === "video") {
                vid.setAttribute("poster", POSTER);
            }
        };
        probe.src = POSTER;
    }

    function wireNav(list) {
        if (!list) return;
        var pairs = [["navPrev", list.prev], ["navNext", list.next]];
        for (var i = 0; i < pairs.length; i++) {
            var node = el(pairs[i][0]);
            var side = pairs[i][1];
            if (!side || !side.token) continue;
            node.href = "/xstrm/" + encodeURIComponent(side.token);
            node.title = (i === 0 ? "Previous: " : "Next: ") + side.name;
            node.setAttribute("aria-label", node.title);
            node.querySelector(".navart").style.backgroundImage =
                'url("/poster/' + encodeURIComponent(side.token) + '")';
            node.classList.add("on");
        }
        if (list.total > 1) {
            addMeta(list.index + " of " + list.total);
        }
    }

    function bootMerged() {
        return customElements.whenDefined("merged-video").then(function () {
            var skin = vid.parentNode;
            var node = document.createElement("merged-video");
            node.setAttribute("playsinline", "");
            node.addEventListener("libmediastreams", function (ev) {
                lmStreams = ev.detail || [];
                lmRebuildMenus();
                el("loading").classList.add("gone");
                clearStall();
            });
            node.addEventListener("mergednotice", function (ev) {
                toast(String(ev.detail || ""));
            });
            node.addEventListener("mergedpreload", function (ev) {
                ensurePartSubs(Number(ev.detail) || 0);
            });
            node.addEventListener("error", function () {
                el("loading").classList.add("gone");
                stall("Playback stopped",
                    "A part could not be loaded after several tries. "
                    + "Reload the page, open the parts page below, or "
                    + "pick a player.");
            });

            try { vid.pause(); } catch (e) { }
            vid.removeAttribute("src");
            try { vid.load(); } catch (e) { }
            skin.replaceChild(node, vid);
            vid = node;
            bindMedia(node, false);

            var kind = nativeHopeless() ? "avp" : "native";
            if (kind === "avp") {
                lmEl = node;
                warmDecoder();
                el("loadingText").textContent = "Starting the decoder";
            }
            return node.setParts(MERGE.parts, 0, kind);
        }).catch(function (e) {
            lmErr(e);
            stall("Cannot play these parts",
                "The merged player could not start. Open the parts "
                + "page below, or pick a player.");
            return false;
        });
    }

    function start(info) {
        var set = info.merge;
        if (set && set.parts && set.parts.length > 1) {
            MERGE = set;
            TRACK_TOKEN = set.parts[0].token;
            APP_SRC = location.origin + "/m3u/"
                + encodeURIComponent(TOKEN);
            DIRECT = location.origin + "/playlist/"
                + encodeURIComponent(TOKEN);
        }
        FILE = info.name || "Untitled";
        MIME = info.mime || "";
        document.title = FILE + " · " + BRAND;
        el("title").textContent = FILE;
        el("title").title = FILE;
        el("now").textContent = FILE;
        el("dl").href = DIRECT;
        if (MERGE) {
            el("dl").removeAttribute("download");
            el("dl").title = "Open the parts page";
            var label = el("dl").lastChild;
            if (label && label.nodeType === 3) {
                label.nodeValue = label.nodeValue.replace(
                    "Download", "All Parts");
            }
        } else {
            el("dl").setAttribute("download", FILE);
        }
        buildApps();
        applySubStyle();
        showArt();
        loadTracks();
        addMeta(bytes(info.size));
        if (MIME) addMeta(MIME);
        if (MERGE) addMeta(MERGE.count + " parts");
        wireNav(info.playlist);

        if (MERGE) {
            if (MERGE.partial) {
                toast("Some parts are missing, playing the rest");
            }
            bootMerged();
        } else {
            bindMedia(vid, true);
            vid.addEventListener("error", function () {
                el("loading").classList.add("gone");
                var e = vid.error;
                if (e && (e.code === 3 || e.code === 4)) {
                    stall("Switching decoder",
                        "This browser cannot decode the file natively. Loading "
                        + "the advanced decoder.");
                    startLibmedia(Math.max(0, vid.currentTime || 0));
                } else {
                    stall("Playback stopped",
                        "The connection dropped or the link expired. Reload " +
                        "the page, or pick a player below.");
                }
            });

            if (nativeHopeless()) {
                lmLog("native cannot open " + MIME + ", decoding directly");
                warmDecoder();
                el("loadingText").textContent = "Starting the decoder";
                startLibmedia(0);
            } else {
                vid.setAttribute("type", MIME);
                vid.src = STREAM;
            }
        }

        setTimeout(function () {
            if (!el("loading").classList.contains("gone")) {
                el("loadingText").textContent =
                    "Still buffering, large files take a moment";
            }
        }, 6000);
    }

    function setLights(on) {
        var b = el("lights");
        document.body.classList.toggle("dark", on);
        b.classList.toggle("on", on);
        b.setAttribute("aria-pressed", on ? "true" : "false");
        b.title = on ? "Turn the lights on" : "Turn the lights off";
        b.setAttribute("aria-label", b.title);
    }

    el("lights").onclick = function () {
        setLights(!document.body.classList.contains("dark"));
    };
    el("dimmer").addEventListener("click", function () { setLights(false); });
    el("dimmer").addEventListener("touchend", function (e) {
        e.preventDefault();
        setLights(false);
    });
    document.addEventListener("keydown", function (e) {
        if (e.key === "Escape" && document.body.classList.contains("dark")) {
            setLights(false);
        }
    });

    window.addEventListener("unhandledrejection", function (e) {
        var r = e && e.reason;
        var msg = r && r.message ? r.message : String(r || "");
        if (!lmEl || !/division by zero/i.test(msg)) return;
        e.preventDefault();
        lmErr(r);
        toast("Playback hit a decoder fault, try reloading");
    });

    el("copy").onclick = function () {
        navigator.clipboard.writeText(location.href).then(
            function () { toast("Page link copied"); },
            function () { toast("Copy failed"); });
    };
    el("copyDl").onclick = function () {
        navigator.clipboard.writeText(DIRECT).then(
            function () {
                toast(MERGE ? "Parts page link copied"
                    : "Direct link copied");
            },
            function () { toast("Copy failed"); });
    };

    if (!TOKEN) {
        fatal("Nothing to play", "This link is missing its file reference.");
        return;
    }

    fetch("/api/stream/" + encodeURIComponent(TOKEN), { cache: "no-store" })
        .then(function (r) {
            if (r.status === 404) throw new Error("gone");
            if (!r.ok) throw new Error("bad");
            return r.json();
        })
        .then(start)
        .catch(function (e) {
            if (e && e.message === "gone") {
                fatal("This file is no longer available",
                    "It was removed from the source chat, or the link is wrong.");
            } else {
                fatal("Could not load this file",
                    "The streaming service did not respond. Try again shortly.");
            }
        });
})();
