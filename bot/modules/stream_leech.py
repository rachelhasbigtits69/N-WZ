"""/sleech: direct link -> Telegram with no disk writes."""

from asyncio import (
    CancelledError, Lock, Semaphore, create_subprocess_exec, create_task,
    TimeoutError, current_task, gather, sleep, wait_for,
)
from asyncio.subprocess import DEVNULL, PIPE
from contextlib import suppress
from io import BytesIO
from json import loads
from mimetypes import guess_type
from os import environ, makedirs, path as ospath, remove
from os.path import basename
from secrets import token_hex
from shutil import which
from types import SimpleNamespace
from time import time
from urllib.parse import parse_qs, quote, unquote, urlparse

from aiofiles import open as aiopen
from aiohttp import ClientSession, ClientTimeout, FormData
from pyrogram import raw
from pyrogram.errors import FloodWait

from bot import DOWNLOAD_DIR, LOGGER, task_dict, task_dict_lock
from bot.core.config_manager import BinConfig, Config
from bot.helper.ext_utils.bot_utils import cmd_exec
from bot.helper.ext_utils.status_utils import (
    MirrorStatus, get_readable_file_size, get_readable_time,
)
from bot.modules.mirror_leech import leech
from bot.helper.telegram_helper.message_utils import (
    delete_status, edit_message, send_message, send_status_message,
    update_status_message,
)

CHUNK = 512 * 1024
SPLIT = 2000 * 1024 * 1024  # Telegram non-premium file limit
SMALL = 10 * 1024 * 1024
_lock = Lock()
_jobs = set()  # running and queued
_current = None
MAX_QUEUE = 10


async def _reader(session, url, start, length):
    """Yield CHUNK-sized blocks of one byte range, resuming after drops."""
    done, fails, buf = 0, 0, bytearray()
    while done < length:
        pos, end = start + done + len(buf), start + length - 1
        try:
            headers = {"Range": f"bytes={pos}-{end}", "Accept-Encoding": "identity"}
            async with session.get(url, headers=headers) as res:
                if res.status != 206 and not (res.status == 200 and pos == 0):
                    raise OSError(f"server returned HTTP {res.status} (resume unsupported?)")
                async for data in res.content.iter_chunked(64 * 1024):
                    buf += data[: length - done - len(buf)]
                    while len(buf) >= CHUNK or (buf and done + len(buf) == length):
                        block = bytes(buf[:CHUNK])
                        del buf[:CHUNK]
                        done += len(block)
                        fails = 0
                        yield block
                    if done == length:
                        return
            raise OSError("connection closed early")
        except (CancelledError, GeneratorExit):
            raise
        except Exception:
            fails += 1
            if fails > 5:
                raise
            await sleep(fails * 2)


async def _invoke(client, query):
    while True:
        try:
            return await client.invoke(query)
        except FloodWait as e:
            await sleep(e.value + 1)


VIDEO_EXT = (".mp4", ".mkv", ".mov", ".m4v", ".webm", ".avi", ".ts")
SEGMENT = 650 * 1024 * 1024  # playable video part, small enough for a 1 GB disk
SPLIT_DIR = f"{DOWNLOAD_DIR}sleech"


class StreamTask:
    """Row in the normal mirror status panel."""

    def __init__(self, message, job):
        user = message.from_user or message.sender_chat
        self.listener = SimpleNamespace(
            message=message, user=user, user_id=user.id, mid=message.id,
            is_super_chat=message.chat.type.name in ("SUPERGROUP", "CHANNEL"),
            progress=True, mode=("Leech", "Stream"),
        )
        self.engine = "Stream Leech"
        self._gid = token_hex(4)
        self._job = job
        self.set("Preparing", 0, MirrorStatus.STATUS_DOWNLOAD)

    def set(self, name, size, state):
        self._name, self._size, self._state = name, size, state
        self._done, self._since = 0, time()

    def update(self, done):
        self._done = min(done, self._size)

    def gid(self):
        return self._gid

    def name(self):
        return self._name

    def size(self):
        return get_readable_file_size(self._size)

    def status(self):
        return self._state

    def processed_bytes(self):
        return get_readable_file_size(self._done)

    def progress(self):
        return f"{round(self._done * 100 / self._size, 2) if self._size else 0}%"

    def _rate(self):
        return self._done / max(time() - self._since, 1)

    def speed(self):
        return f"{get_readable_file_size(self._rate())}/s"

    def eta(self):
        rate = self._rate()
        return get_readable_time((self._size - self._done) / rate) if rate else "-"

    def task(self):
        return self

    async def cancel_task(self):
        self._job.cancel()


async def _file_blocks(path):
    async with aiopen(path, "rb") as f:
        while block := await f.read(CHUNK):
            yield block


async def _probe(source):
    """(duration, width, height) of a local file or HTTP link; zeros if unknown."""
    out, _, code = await cmd_exec(
        ["ffprobe", "-v", "error", "-print_format", "json", "-show_format",
         "-show_streams", source], timeout=120)
    if code != 0:
        return 0, 0, 0
    info = loads(out)
    video = next((x for x in info.get("streams", [])
                  if x.get("codec_type") == "video"), {})
    duration = float(info.get("format", {}).get("duration") or 0)
    return duration, video.get("width", 0), video.get("height", 0)


async def _thumbnail(source, duration):
    path = f"{SPLIT_DIR}/thumb_{token_hex(4)}.jpg"
    _, _, code = await cmd_exec(
        [BinConfig.FFMPEG_NAME, "-v", "error", "-threads", "1", "-ss",
         str(int(duration / 2)), "-i", source, "-frames:v", "1", "-vf",
         "scale=320:320:force_original_aspect_ratio=decrease", "-y", path],
        timeout=120)
    return path if code == 0 and ospath.exists(path) else None


async def _upload(client, chat_id, blocks, length, name, task, meta):
    """Upload an async stream of CHUNK blocks as one Telegram file."""
    duration, width, height, thumb = meta or (0, 0, 0, None)
    if length <= SMALL:
        data = BytesIO()
        async for block in blocks:
            data.write(block)
        data.name = name
        data.seek(0)
        if meta:
            await client.send_video(
                chat_id, data, file_name=name, duration=int(duration), width=width,
                height=height, thumb=thumb, supports_streaming=True)
        else:
            await client.send_document(chat_id, data, file_name=name)
        return
    file_id, total = client.rnd_id(), (length + CHUNK - 1) // CHUNK
    window, pending, index = Semaphore(4), set(), 0

    async def put(i, block):
        try:
            await _invoke(client, raw.functions.upload.SaveBigFilePart(
                file_id=file_id, file_part=i, file_total_parts=total, bytes=block))
        finally:
            window.release()

    try:
        async for block in blocks:
            await window.acquire()
            for t in [t for t in pending if t.done()]:
                pending.remove(t)
                t.result()
            pending.add(create_task(put(index, block)))
            index += 1
            task.update(index * CHUNK)
        await gather(*pending)
    finally:
        for t in pending:
            t.cancel()

    attributes = [raw.types.DocumentAttributeFilename(file_name=name)]
    if meta:
        attributes.append(raw.types.DocumentAttributeVideo(
            duration=int(duration), w=width, h=height, supports_streaming=True))
    mime = guess_type(name)[0] or ("video/mp4" if meta else "application/octet-stream")
    await _invoke(client, raw.functions.messages.SendMedia(
        peer=await client.resolve_peer(chat_id),
        media=raw.types.InputMediaUploadedDocument(
            file=raw.types.InputFileBig(id=file_id, parts=total, name=name),
            mime_type=mime,
            attributes=attributes,
            thumb=await client.save_file(thumb) if thumb else None,
            force_file=not meta,
        ),
        message=name.replace("<", "").replace(">", ""),
        random_id=client.rnd_id(),
    ))


async def _cut(url, out, start, size, task):
    """Copy (no re-encode) one segment of the remote video to disk."""
    subs = ["-map", "0:s?"] if out.endswith(".mkv") else []
    proc = await create_subprocess_exec(
        BinConfig.FFMPEG_NAME, "-v", "error", "-threads", "1",
        "-reconnect", "1", "-reconnect_streamed", "1", "-reconnect_delay_max", "30",
        "-ss", f"{start:.2f}", "-i", url, "-fs", str(size),
        "-map", "0:v:0", "-map", "0:a?", *subs, "-c", "copy", "-y", out,
        stdout=DEVNULL, stderr=PIPE,
    )
    error = create_task(proc.stderr.read())
    try:
        while proc.returncode is None:
            with suppress(FileNotFoundError):
                task.update(ospath.getsize(out))
            with suppress(TimeoutError):
                await wait_for(proc.wait(), 3)
        if proc.returncode != 0:
            tail = (await error).decode(errors="replace").strip()[-200:]
            raise ValueError("ffmpeg could not split this video: "
                             + tail.replace(url, "link").replace("<", "(").replace(">", ")"))
    finally:
        if proc.returncode is None:
            proc.kill()
            await proc.wait()
        error.cancel()


async def _split_video(client, chat_id, url, size, name, info, thumb, task):
    """Cut, upload and delete one playable part at a time."""
    duration, width, height = info
    stem, ext = ospath.splitext(name)
    start, number = 0, 1
    while True:
        part = f"{stem}.part{number:03}{ext}"
        path = f"{SPLIT_DIR}/{token_hex(4)}{ext}"
        try:
            task.set(part, min(SEGMENT, size), MirrorStatus.STATUS_SPLIT)
            await _cut(url, path, start, SEGMENT, task)
            length = ospath.getsize(path)
            got, w, h = await _probe(path)
            if got <= 3:
                raise ValueError("ffmpeg produced an unusable part")
            task.set(part, length, MirrorStatus.STATUS_UPLOAD)
            await _upload(client, chat_id, _file_blocks(path), length, part, task,
                          (got, w or width, h or height, thumb))
        finally:
            with suppress(FileNotFoundError):
                remove(path)
        if start + got >= duration - 1:
            return number
        start += got - 3  # small overlap so no scene is lost at the cut
        number += 1


RD_API = "https://api.real-debrid.com/rest/1.0"
RD_FAILED = ("error", "magnet_error", "virus", "dead")


async def _rd(session, method, path, **kwargs):
    headers = {"Authorization": f"Bearer {Config.REAL_DEBRID_API}"}
    async with session.request(method, RD_API + path, headers=headers, **kwargs) as res:
        if res.status >= 400:
            raise ValueError(f"Real-Debrid returned HTTP {res.status}")
        return None if res.status == 204 else await res.json()


async def _rd_links(session, magnet, torrent, status):
    """Have Real-Debrid fetch the torrent, then return one direct link per file."""
    if torrent:
        added = await _rd(session, "PUT", "/torrents/addTorrent", data=torrent)
    else:
        added = await _rd(session, "POST", "/torrents/addMagnet", data={"magnet": magnet})
    selected, last = False, 0
    deadline = time() + 6 * 3600
    while time() < deadline:
        info = await _rd(session, "GET", f"/torrents/info/{added['id']}")
        state = info["status"]
        if state == "waiting_files_selection" and not selected:
            await _rd(session, "POST", f"/torrents/selectFiles/{added['id']}",
                      data={"files": "all"})
            selected = True
        elif state == "downloaded":
            return [
                (await _rd(session, "POST", "/unrestrict/link",
                           data={"link": link}))["download"]
                for link in info["links"]
            ]
        elif state in RD_FAILED:
            raise ValueError(f"Real-Debrid torrent status: {state}")
        if time() - last > 15:
            last = time()
            await edit_message(
                status, f"Real-Debrid: {state} {info.get('progress', 0)}%")
        await sleep(10)
    raise ValueError("Real-Debrid took more than 6 hours")


async def _stream(client, message, session, url, task):
    probe = {"Range": "bytes=0-0", "Accept-Encoding": "identity"}
    for attempt in range(4):
        try:
            async with session.get(url, headers=probe) as res:
                res.raise_for_status()
                if res.status == 206:
                    size = res.headers.get("Content-Range", "").rpartition("/")[2]
                else:
                    size = res.headers.get("Content-Length", "")
                if not size.isdigit() or not int(size):
                    raise ValueError("the server does not report the file size")
                if res.content_type == "text/html":
                    raise ValueError("this is a web page, not a direct file link")
                disp = res.content_disposition
                name = (disp.filename if disp else None) or unquote(
                    basename(res.url.path))
                final_url = str(res.url)
            break
        except ValueError:
            raise
        except Exception:
            if attempt == 3:
                raise
            await sleep(2 * (attempt + 1))
    size = int(size)
    name = basename(name or "file.bin")[-55:]
    chat_id = message.chat.id
    if dump := str(Config.LEECH_DUMP_CHAT).split("|")[0].strip():
        chat_id = int(dump) if dump.lstrip("-").isdigit() else dump

    video, info, thumb = name.lower().endswith(VIDEO_EXT), (0, 0, 0), None
    if video:
        makedirs(SPLIT_DIR, exist_ok=True)
        task.set(name, size, MirrorStatus.STATUS_CHECK)
        info = await _probe(final_url)
        thumb = await _thumbnail(final_url, info[0])
    try:
        if video and size > SPLIT:
            if not info[0]:
                raise ValueError("cannot read the video duration, so cannot split it")
            return await _split_video(
                client, chat_id, final_url, size, name, info, thumb, task)
        parts = (size + SPLIT - 1) // SPLIT
        for n in range(parts):
            start = n * SPLIT
            length = min(SPLIT, size - start)
            part = name if parts == 1 else f"{name}.{n + 1:03}"
            task.set(part, length, MirrorStatus.STATUS_UPLOAD)
            await _upload(client, chat_id, _reader(session, final_url, start, length),
                          length, part, task, (*info, thumb) if video else None)
        return parts
    finally:
        if thumb:
            with suppress(FileNotFoundError):
                remove(thumb)


TS_BIN = "torrserver"
TS_API = "http://127.0.0.1:8095"
TS_DIR = "/tmp/torrserver"


async def _stop(proc):
    with suppress(ProcessLookupError):  # it may already have exited
        proc.kill()
    await proc.wait()


async def _ts_start(session):
    """Run TorrServer on localhost only, with a small RAM-only cache."""
    sets = None
    makedirs(TS_DIR, exist_ok=True)  # TorrServer exits if this is missing
    log_path = f"{TS_DIR}/server.log"
    with open(log_path, "wb") as log:
        proc = await create_subprocess_exec(
            TS_BIN, "--ip", "127.0.0.1", "--port", "8095", "--path", TS_DIR,
            stdout=log, stderr=log,
            env={**environ, "GOMEMLIMIT": "128MiB", "GODEBUG": "madvdontneed=1"},
        )
    try:
        for _ in range(30):
            if proc.returncode is not None:
                break
            try:
                sets = await _ts(session, "/settings", json={"action": "get"})
                break
            except Exception:
                await sleep(1)
        if proc.returncode is not None or not sets:
            with open(log_path, errors="replace") as log:
                tail = " | ".join(log.read().strip().splitlines()[-3:])
            LOGGER.error(f"TorrServer failed (exit {proc.returncode}): {tail}")
            raise ValueError(
                f"TorrServer did not start (exit {proc.returncode}): "
                f"{tail[-300:].replace('<', '(').replace('>', ')') or 'no output'}")
        sets.update(CacheSize=48 * 1024 * 1024, UseDisk=False,
                    PreloadCache=0, ConnectionsLimit=20)
        await _ts(session, "/settings", json={"action": "set", "sets": sets})
    except BaseException:
        await _stop(proc)
        raise
    return proc


async def _ts(session, path, **kwargs):
    async with session.post(TS_API + path, **kwargs) as res:
        res.raise_for_status()
        body = await res.text()
        return loads(body) if body.strip() else None


async def _ts_links(session, link, torrent, status):
    """Add a magnet or .torrent, then return a local stream URL for every file."""
    if torrent:
        form = FormData()
        form.add_field("file", torrent, filename="upload.torrent")
        added = await _ts(session, "/torrent/upload", data=form)
    else:
        added = await _ts(session, "/torrents", json={
            "action": "add", "link": link, "save_to_db": False})
    if isinstance(added, list):
        added = added[0]
    await edit_message(status, "TorrServer: waiting for peers...")
    for _ in range(60):
        info = await _ts(session, "/torrents", json={
            "action": "get", "hash": added["hash"]})
        if files := (info or {}).get("file_stats"):
            return [
                f"{TS_API}/stream/{quote(basename(item['path']))}"
                f"?link={added['hash']}&index={item['id']}&play"
                for item in files if item.get("length")
            ]
        await sleep(5)
    raise ValueError("no file list after 5 minutes (too few seeders?)")


async def _drop_status(message):
    async with task_dict_lock:
        task_dict.pop(message.id, None)
        left = len(task_dict)
    if left:
        await update_status_message(message.chat.id, force=True)
    else:
        await delete_status()


async def _torrent_source(client, message, arg):
    """Return (magnet, torrent_bytes) if this is a torrent request, else None."""
    reply = message.reply_to_message
    doc = reply.document if reply else None
    if arg.startswith("magnet:"):
        return arg, None
    if not arg and doc and (doc.file_name or "").lower().endswith(".torrent"):
        return None, doc
    if urlparse(arg).path.lower().endswith(".torrent"):
        return None, arg
    return None


async def stream_leech(client, message):
    args = (message.text or "").split(maxsplit=1)
    arg = args[1].strip() if len(args) > 1 else ""
    reply = message.reply_to_message
    if not arg and reply and reply.text:
        arg = reply.text.split()[0]
    if Config.DISABLE_LEECH:
        await send_message(message, "Leech is disabled.")
        return
    source = await _torrent_source(client, message, arg)
    if source and not Config.REAL_DEBRID_API and not which(TS_BIN):
        # No debrid key and no TorrServer: use the normal leech (aria2, saved to disk, size limited)
        await send_message(
            message, "TorrServer is not installed, so using normal leech (small torrents only).")
        await leech(client, message)
        return
    if not source and urlparse(arg).scheme not in ("http", "https"):
        await send_message(
            message, "Send /sleech with a direct link, magnet or torrent link, "
            "or reply to one (or to a .torrent file).")
        return
    if len(_jobs) >= MAX_QUEUE:
        await send_message(message, f"Stream queue is full ({MAX_QUEUE}).")
        return
    job = create_task(_queued(client, message, arg, source))
    _jobs.add(job)
    job.add_done_callback(_jobs.discard)


async def _queued(client, message, arg, source):
    """Wait for a turn (first come, first served), showing QueueDl in the status."""
    global _current
    label = parse_qs(urlparse(arg).query).get("dn", [""])[0] if arg.startswith(
        "magnet:") else unquote(basename(urlparse(arg).path))
    task = StreamTask(message, current_task())
    task.set((label or "torrent")[-55:], 0, MirrorStatus.STATUS_QUEUEDL)
    try:
        async with task_dict_lock:
            task_dict[message.id] = task
        await send_status_message(message)
        async with _lock:
            _current = current_task()
            await _run(client, message, arg, source, task)
    except CancelledError:
        await send_message(message, "Queued stream leech cancelled.")
    finally:
        await _drop_status(message)


async def _run(client, message, arg, source, task):
    status = await send_message(message, "Checking link...")
    task.set(task.name(), 0, MirrorStatus.STATUS_DOWNLOAD)
    stage = "link check"
    proc = None
    try:
        timeout = ClientTimeout(total=None, sock_connect=30, sock_read=120)
        async with ClientSession(
            timeout=timeout, headers={"User-Agent": "Wget/1.21"}
        ) as session:
            urls = [arg]
            if source:
                magnet, torrent = source
                if Config.REAL_DEBRID_API:
                    stage = "Real-Debrid"
                    if isinstance(torrent, str):
                        async with session.get(torrent) as res:
                            res.raise_for_status()
                            torrent = await res.read()
                    elif torrent:
                        data = await client.download_media(torrent, in_memory=True)
                        torrent = bytes(data.getbuffer())
                    urls = await _rd_links(session, magnet, torrent, status)
                else:
                    stage = "TorrServer"
                    if isinstance(torrent, str):
                        magnet, torrent = torrent, None
                    elif torrent:
                        data = await client.download_media(torrent, in_memory=True)
                        torrent = bytes(data.getbuffer())
                    proc = await _ts_start(session)
                    urls = await _ts_links(session, magnet, torrent, status)
            stage = "transfer"
            total = 0
            for url in urls:
                total += await _stream(client, message, session, url, task)
        await edit_message(status, f"Done: {total} file(s) uploaded.")
    except CancelledError:
        await edit_message(status, "Stream leech cancelled.")
    except Exception as e:
        reason = str(e) if isinstance(e, ValueError) else type(e).__name__
        LOGGER.error(f"Stream leech failed at {stage}: {type(e).__name__}")
        await edit_message(status, f"Stream leech failed at {stage}: {reason}")
    finally:
        if proc:
            await _stop(proc)


async def cancel_stream_leech(_, message):
    """/cancelsleech stops the running job; /cancelsleech all empties the queue too."""
    if not _jobs:
        await send_message(message, "No stream leech is running.")
    elif message.text.split()[1:2] == ["all"]:
        for job in list(_jobs):
            job.cancel()
    elif _current and not _current.done():
        _current.cancel()
