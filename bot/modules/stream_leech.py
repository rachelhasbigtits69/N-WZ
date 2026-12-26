"""/sleech: direct link -> Telegram with no disk writes."""

from asyncio import CancelledError, Lock, Semaphore, create_task, current_task, gather, sleep
from io import BytesIO
from mimetypes import guess_type
from os.path import basename
from time import time
from urllib.parse import unquote, urlparse

from aiohttp import ClientSession, ClientTimeout
from pyrogram import raw
from pyrogram.errors import FloodWait

from bot import LOGGER
from bot.core.config_manager import Config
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
        await client.send_document(chat_id, data, file_name=name, force_document=True)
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


async def stream_leech(client, message):
    global _task
    args = message.text.split(maxsplit=1)
    url = args[1].strip() if len(args) > 1 else ""
    if urlparse(url).scheme not in ("http", "https"):
        await send_message(message, "Usage: /sleech <direct link>")
        return
    if Config.DISABLE_LEECH:
        await send_message(message, "Leech is disabled.")
        return
    if _lock.locked():
        await send_message(message, "A stream leech is already running.")
        return
    async with _lock:
        _task = current_task()
        status = await send_message(message, "Checking link...")
        try:
            timeout = ClientTimeout(total=None, sock_connect=30, sock_read=120)
            async with ClientSession(timeout=timeout) as session:
                probe = {"Range": "bytes=0-0", "Accept-Encoding": "identity"}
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
            await edit_message(status, f"Done: {parts} file(s) uploaded.")
        except CancelledError:
            await edit_message(status, "Stream leech cancelled.")
        except Exception as e:
            LOGGER.error(f"Stream leech failed: {type(e).__name__}")
            await edit_message(status, f"Stream leech failed: {type(e).__name__}")
        finally:
            _task = None


async def cancel_stream_leech(_, message):
    if _task:
        _task.cancel()
    else:
        await send_message(message, "No stream leech is running.")
