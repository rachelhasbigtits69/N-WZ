<div align="center">

<img src="../assets/rmlx.png" alt="RMLX: Mirror. Leech. Anywhere.">

### Знакомый вам WZML-X, написанный заново на Rust

[![Release](https://img.shields.io/github/v/release/SilentDemonSD/RMLX?style=for-the-badge&labelColor=140A06&color=F4511E)](https://github.com/SilentDemonSD/RMLX/releases/latest) [![License](https://img.shields.io/badge/License-AGPL--3.0-F4511E?style=for-the-badge&labelColor=140A06)](../../LICENSE) [![Telegram](https://img.shields.io/badge/Telegram-Community-F4511E?style=for-the-badge&labelColor=140A06&logo=telegram&logoColor=white)](https://t.me/WZML_X)

[English](../../README.md) · [हिन्दी](README.hi.md) · [বাংলা](README.bn.md) · [Bahasa Indonesia](README.id.md) · [Español](README.es.md) · [Português](README.pt-BR.md) · **Русский** · [العربية](README.ar.md) · [简体中文](README.zh-CN.md)

</div>

> [!NOTE]
> Это перевод. Самая свежая версия — [README на английском](../../README.md).

RMLX — бот для Telegram, который скачивает почти откуда угодно, обрабатывает файлы и отправляет их в Telegram или в ваше облако. Это следующий шаг после [WZML-X](https://github.com/SilentDemonSD/WZML-X): одна лёгкая программа для Windows и Linux.

<img src="../assets/telegram.png" alt="Три сообщения бота: выполняемая задача, завершённый leech с файлами и меню настроек">

## Установка

Понадобятся четыре значения:

| | Где взять |
|:--|:--|
| `BOT_TOKEN` | отправьте `/newbot` боту [@BotFather](https://t.me/BotFather) |
| `OWNER_ID` | ваш собственный id в Telegram, его покажет [@userinfobot](https://t.me/userinfobot) |
| `TELEGRAM_API`, `TELEGRAM_HASH` | [my.telegram.org](https://my.telegram.org), раздел *API development tools* |

**Windows:** откройте [RMLX-Setup.exe](https://rmlx.mysterysd.in/RMLX-Setup.exe) или выполните в PowerShell:

```powershell
irm https://rmlx.mysterysd.in/install.ps1 | iex
```

**Linux:** 64-битный Intel или AMD, в терминале:

```bash
curl -fsSL https://rmlx.mysterysd.in/install.sh | bash
```

Затем отправьте боту `/start`. Ручная установка, обновления и проверка загрузки описаны в [руководстве по установке](../install.md).

> [!TIP]
> Много ботов на одном сервере? [RView](https://github.com/SilentDemonSD/RView) установит их все и поможет ими управлять.

## Возможности

<details>
<summary><b>Скачивание</b></summary>

- Прямые ссылки, сайты yt-dlp с выбором размера, Google Drive, MEGA, rclone, файлы и ссылки Telegram
- JDownloader, Usenet через SABnzbd, Seedr, а через плагин — MediaFire, Gofile, TeraBox и другие
- AllDebrid, Real-Debrid и Debrid-Link через плагины
- Много ссылок в одном сообщении, список из текстового файла или несколько ссылок в одну папку

</details>

<details>
<summary><b>Торренты</b></summary>

- Встроенный движок для magnet-ссылок и файлов `.torrent`; qBittorrent и aria2 необязательны
- Торренты больше свободного места: скачиваются и отправляются по несколько файлов
- Выбор файлов до скачивания, раздача после него
- Поиск по торрент-сайтам

</details>

<details>
<summary><b>Отправка в Telegram</b></summary>

- Файлы до 2 ГБ, с Premium-сессией до 4 ГБ; большие файлы делятся на части
- Своя подпись, префикс, суффикс и миниатюра; как медиа или как документ
- Альбомы, MediaInfo, копии в ваши чаты и в личный чат

</details>

<details>
<summary><b>Облака и файлообменники</b></summary>

- Google Drive, любое облако rclone, YouTube, а через плагины — Gofile, PixelDrain и другие
- Копирование между облаками или чатами без скачивания
- Поиск, подсчёт и удаление в Google Drive, раскладка по категориям

</details>

<details>
<summary><b>Файлы и медиа</b></summary>

- Архивация и распаковка с паролем, объединение и разделение
- Правила переименования, метаданные, скриншоты, фрагменты видео, миниатюры
- Конвертация аудио и видео или собственные команды FFmpeg

</details>

<details>
<summary><b>Веб и API</b></summary>

- Полноценная панель в браузере, светлая или тёмная
- Просмотр в браузере файлов, которые хранятся в Telegram
- Токены для ваших инструментов только с выбранными правами

</details>

<details>
<summary><b>Управление</b></summary>

- Очереди, лимиты размера и дневные лимиты для бота и для каждого пользователя
- Свои настройки у каждого пользователя, с экспортом и импортом
- RSS-ленты с фильтрами и задачи, которые продолжаются после перезапуска
- Владелец, sudo-пользователи, разрешённые чаты и темы, обязательные каналы

</details>

<details>
<summary><b>Безопасность</b></summary>

- Плагины работают в песочнице только с одобренным вами доступом
- Обновления должны быть подписаны, а `rmlx rollback` возвращает предыдущую версию
- Секреты в MongoDB можно зашифровать своим ключом

</details>

## Почему RMLX

<img src="../assets/rmlx-vs-wzmlx.png" alt="RMLX и WZML-X. Память в простое: 28 МБ против 134 МБ. Запуск: 0,13 с против 1,1 с. Размер на диске: 96 МБ против 460 МБ.">

[Как это измерялось](../performance.md)

## Веб-панель

Всё из браузера: загрузки, поиск, облако, ленты, настройки, пользователи и плагины.

<img src="../assets/web/tasks.png" alt="Страница Downloads веб-панели с тремя загрузками">

Добавьте это в начало `config.toml`, перезапустите бота и откройте <http://localhost:8080>:

```toml
PORT = 8080
BASE_URL = "http://localhost:8080"
WEB_ACCESS_PASSWORD = "a long password"
```

## Миграция

1. Остановите WZML-X. Оставьте те же `BOT_TOKEN`, `OWNER_ID` и `DATABASE_URL`.
2. Выполните `rmlx migrate --dry-run`, чтобы увидеть, что будет перенесено.
3. Запустите RMLX.

RMLX только читает старую базу данных, поэтому вернуться можно в любой момент. Смотрите, [что работает иначе](../release-notes/1.0.0.md).

## Документация

[Установка и обновление](../install.md) · [Все настройки](../config.md) · [Что нового](../release-notes/1.0.0.md) · [Написать плагин](../plugins.md)

> [!IMPORTANT]
> Никому не показывайте `config.toml` и папку `data/`: в них токен бота и ваши настройки.

[AGPL-3.0-only](../../LICENSE). Крейты для плагинов — MIT или Apache-2.0, поэтому у плагина может быть любая лицензия.
