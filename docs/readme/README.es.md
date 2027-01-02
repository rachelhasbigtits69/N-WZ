<div align="center">

<img src="../assets/rmlx.png" alt="RMLX: Mirror. Leech. Anywhere.">

### El WZML-X que conoces, rehecho desde cero en Rust

[![Release](https://img.shields.io/github/v/release/SilentDemonSD/RMLX?style=for-the-badge&labelColor=140A06&color=F4511E)](https://github.com/SilentDemonSD/RMLX/releases/latest) [![License](https://img.shields.io/badge/License-AGPL--3.0-F4511E?style=for-the-badge&labelColor=140A06)](../../LICENSE) [![Telegram](https://img.shields.io/badge/Telegram-Community-F4511E?style=for-the-badge&labelColor=140A06&logo=telegram&logoColor=white)](https://t.me/WZML_X)

[English](../../README.md) · [हिन्दी](README.hi.md) · [বাংলা](README.bn.md) · [Bahasa Indonesia](README.id.md) · **Español** · [Português](README.pt-BR.md) · [Русский](README.ru.md) · [العربية](README.ar.md) · [简体中文](README.zh-CN.md)

</div>

> [!NOTE]
> Esto es una traducción. La versión más reciente es el [README en inglés](../../README.md).

RMLX es un bot de Telegram que descarga desde casi cualquier sitio, procesa tus archivos y los envía a Telegram o a tu nube. Es el siguiente paso de [WZML-X](https://github.com/SilentDemonSD/WZML-X): un solo programa ligero para Windows y Linux.

<img src="../assets/telegram.png" alt="Tres mensajes del bot: una tarea en marcha, un leech terminado con sus archivos y el menú de ajustes">

## Instalación

Necesitas cuatro valores:

| | Dónde conseguirlo |
|:--|:--|
| `BOT_TOKEN` | envía `/newbot` a [@BotFather](https://t.me/BotFather) |
| `OWNER_ID` | tu propio id de Telegram, con [@userinfobot](https://t.me/userinfobot) |
| `TELEGRAM_API`, `TELEGRAM_HASH` | [my.telegram.org](https://my.telegram.org), en *API development tools* |

**Windows:** abre [RMLX-Setup.exe](https://rmlx.mysterysd.in/RMLX-Setup.exe) o ejecuta esto en PowerShell:

```powershell
irm https://rmlx.mysterysd.in/install.ps1 | iex
```

**Linux:** Intel o AMD de 64 bits, en una terminal:

```bash
curl -fsSL https://rmlx.mysterysd.in/install.sh | bash
```

Después envía `/start` a tu bot. La instalación manual, las actualizaciones y cómo comprobar una descarga están en la [guía de instalación](../install.md).

> [!TIP]
> ¿Muchos bots en un servidor? [RView](https://github.com/SilentDemonSD/RView) los instala y gestiona todos.

## Funciones

<details>
<summary><b>Descargas</b></summary>

- Enlaces directos, sitios de yt-dlp con menú de tamaños, Google Drive, MEGA, rclone, archivos y enlaces de Telegram
- JDownloader, Usenet con SABnzbd, Seedr, y MediaFire, Gofile, TeraBox y más con un plugin
- AllDebrid, Real-Debrid y Debrid-Link con plugins
- Muchos enlaces en un mensaje, una lista desde un archivo de texto o varios enlaces en una sola carpeta

</details>

<details>
<summary><b>Torrents</b></summary>

- Motor incluido para magnets y archivos `.torrent`; qBittorrent y aria2 son opcionales
- Torrents mayores que tu espacio libre, enviados unos pocos archivos cada vez
- Elige los archivos antes de descargar y comparte después
- Búsqueda en sitios de torrents

</details>

<details>
<summary><b>Subidas a Telegram</b></summary>

- Archivos de hasta 2 GB, o 4 GB con una sesión Premium; los mayores se dividen
- Tu propio texto, prefijo, sufijo y miniatura; como multimedia o como documento
- Álbumes, MediaInfo, copias a tus chats y a tu chat privado

</details>

<details>
<summary><b>Nubes y sitios de archivos</b></summary>

- Google Drive, cualquier nube de rclone, YouTube, y Gofile, PixelDrain y otros con plugins
- Copia entre nubes o chats sin descargar
- Busca, cuenta y borra en Google Drive, y ordena las subidas por categoría

</details>

<details>
<summary><b>Archivos y multimedia</b></summary>

- Comprimir y extraer con contraseña, unir y dividir
- Reglas de nombres, metadatos, capturas, vídeos de muestra, miniaturas
- Convierte audio y vídeo, o usa tus propios comandos de FFmpeg

</details>

<details>
<summary><b>Web y API</b></summary>

- Un panel completo en el navegador, claro u oscuro
- Mira archivos en el navegador sin sacarlos de Telegram
- Tokens para tus herramientas, solo con los permisos que elijas

</details>

<details>
<summary><b>Control</b></summary>

- Colas, límites de tamaño y límites diarios, para el bot y para cada usuario
- Ajustes propios para cada usuario, con exportación e importación
- Feeds RSS con filtros y tareas que continúan tras un reinicio
- Propietario, usuarios sudo, chats y temas permitidos, canales obligatorios

</details>

<details>
<summary><b>Seguridad</b></summary>

- Los plugins se ejecutan aislados y solo con el acceso que apruebas
- Las actualizaciones deben estar firmadas y `rmlx rollback` vuelve a la versión anterior
- Los secretos en MongoDB se pueden cifrar con tu propia clave

</details>

## Por qué RMLX

<img src="../assets/rmlx-vs-wzmlx.png" alt="RMLX frente a WZML-X. Memoria en reposo: 28 MB frente a 134 MB. Arranque: 0,13 s frente a 1,1 s. Tamaño en disco: 96 MB frente a 460 MB.">

[Cómo se midió](../performance.md)

## Panel web

Todo desde el navegador: descargas, búsqueda, nube, feeds, ajustes, usuarios y plugins.

<img src="../assets/web/tasks.png" alt="La página Downloads del panel web con tres descargas en marcha">

Pon esto al principio de `config.toml`, reinicia y abre <http://localhost:8080>:

```toml
PORT = 8080
BASE_URL = "http://localhost:8080"
WEB_ACCESS_PASSWORD = "a long password"
```

## Migración

1. Detén WZML-X. Conserva los mismos `BOT_TOKEN`, `OWNER_ID` y `DATABASE_URL`.
2. Ejecuta `rmlx migrate --dry-run` para ver qué se importará.
3. Inicia RMLX.

RMLX solo lee la base de datos antigua, así que puedes volver cuando quieras. Mira [qué funciona distinto](../release-notes/1.0.0.md).

## Documentación

[Instalar y actualizar](../install.md) · [Todos los ajustes](../config.md) · [Notas de la versión](../release-notes/1.0.0.md) · [Crear un plugin](../plugins.md)

> [!IMPORTANT]
> Mantén en privado `config.toml` y la carpeta `data/`: contienen el token de tu bot y tus ajustes.

[AGPL-3.0-only](../../LICENSE). Los crates de plugins son MIT o Apache-2.0, así que un plugin puede llevar cualquier licencia.
