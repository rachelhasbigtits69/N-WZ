"""/sleech: direct link -> Telegram with no disk writes."""

from asyncio import (
    CancelledError, Lock, Semaphore, create_subprocess_exec, create_task,
    current_task, gather, sleep,
)
from contextlib import suppress
from io import BytesIO
from json import loads
from mimetypes import guess_type
from os import environ, makedirs
from os.path import basename
from shutil import which
from time import time
from urllib.parse import quote, unquote, urlparse

from aiohttp import ClientSession, ClientTimeout, FormData
from pyrogram import raw
from pyrogram.errors import FloodWait

from bot import LOGGER
from bot.core.config_manager import Config
from bot.modules.mirror_leech import leech
from bot.helper.telegram_helper.message_utils import edit_message, send_message

CHUNK = 512 * 1024
SPLIT = 2000 * 1024 * 1024  # Telegram non-premium file limit
SMALL = 10 * 1024 * 1024
_lock = Lock()
_task = None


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


async def _send_part(client, chat_id, session, url, start, length, name, report):
    if length <= SMALL:
        data = BytesIO()
        async for block in _reader(session, url, start, length):
            data.write(block)
        data.name = name
        data.seek(0)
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
        async for block in _reader(session, url, start, length):
            await window.acquire()
            for t in [t for t in pending if t.done()]:
                pending.remove(t)
                t.result()
            pending.add(create_task(put(index, block)))
            index += 1
            await report(start + index * CHUNK)
        await gather(*pending)
    finally:
        for t in pending:
            t.cancel()

    await _invoke(client, raw.functions.messages.SendMedia(
        peer=await client.resolve_peer(chat_id),
        media=raw.types.InputMediaUploadedDocument(
            file=raw.types.InputFileBig(id=file_id, parts=total, name=name),
            mime_type=guess_type(name)[0] or "application/octet-stream",
            attributes=[raw.types.DocumentAttributeFilename(file_name=name)],
            force_file=True,
        ),
        message=name.replace("<", "").replace(">", ""),
        random_id=client.rnd_id(),
    ))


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


async def _stream(client, message, session, url, status):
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
    parts = (size + SPLIT - 1) // SPLIT
    chat_id = message.chat.id
    if dump := str(Config.LEECH_DUMP_CHAT).split("|")[0].strip():
        chat_id = int(dump) if dump.lstrip("-").isdigit() else dump
    last = 0

    async def report(sent):
        nonlocal last
        if time() - last > 15:
            last = time()
            await edit_message(
                status, f"Streaming: {min(sent * 100 // size, 100)}%")

    for n in range(parts):
        start = n * SPLIT
        part_name = name if parts == 1 else f"{name}.{n + 1:03}"
        await _send_part(client, chat_id, session, final_url, start,
                         min(SPLIT, size - start), part_name, report)
    return parts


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
    global _task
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
    if _lock.locked():
        await send_message(message, "A stream leech is already running.")
        return
    async with _lock:
        _task = current_task()
        status = await send_message(message, "Checking link...")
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
                    total += await _stream(client, message, session, url, status)
            await edit_message(status, f"Done: {total} file(s) uploaded.")
        except CancelledError:
            await edit_message(status, "Stream leech cancelled.")
        except Exception as e:
            reason = str(e) if isinstance(e, ValueError) else type(e).__name__
            LOGGER.error(f"Stream leech failed at {stage}: {type(e).__name__}")
            await edit_message(status, f"Stream leech failed at {stage}: {reason}")
        finally:
            _task = None
            if proc:
                await _stop(proc)


async def cancel_stream_leech(_, message):
    if _task:
        _task.cancel()
    else:
        await send_message(message, "No stream leech is running.")
