<div align="center">

<img src="../assets/rmlx.png" alt="RMLX: Mirror. Leech. Anywhere.">

### WZML-X yang Anda kenal, dibangun ulang dari nol dengan Rust

[![Release](https://img.shields.io/github/v/release/SilentDemonSD/RMLX?style=for-the-badge&labelColor=140A06&color=F4511E)](https://github.com/SilentDemonSD/RMLX/releases/latest) [![License](https://img.shields.io/badge/License-AGPL--3.0-F4511E?style=for-the-badge&labelColor=140A06)](../../LICENSE) [![Telegram](https://img.shields.io/badge/Telegram-Community-F4511E?style=for-the-badge&labelColor=140A06&logo=telegram&logoColor=white)](https://t.me/WZML_X)

[English](../../README.md) · [हिन्दी](README.hi.md) · [বাংলা](README.bn.md) · **Bahasa Indonesia** · [Español](README.es.md) · [Português](README.pt-BR.md) · [Русский](README.ru.md) · [العربية](README.ar.md) · [简体中文](README.zh-CN.md)

</div>

> [!NOTE]
> Ini terjemahan. Versi terbaru ada di [README bahasa Inggris](../../README.md).

RMLX adalah bot Telegram yang mengunduh dari hampir mana saja, memproses file Anda, lalu mengirimnya ke Telegram atau cloud Anda. Ini langkah berikutnya dari [WZML-X](https://github.com/SilentDemonSD/WZML-X): satu program ringan untuk Windows dan Linux.

<img src="../assets/telegram.png" alt="Tiga pesan bot: tugas yang berjalan, leech yang selesai dengan filenya, dan menu pengaturan">

## Instalasi

Anda perlu empat nilai:

| | Cara mendapatkannya |
|:--|:--|
| `BOT_TOKEN` | kirim `/newbot` ke [@BotFather](https://t.me/BotFather) |
| `OWNER_ID` | id Telegram Anda sendiri, dari [@userinfobot](https://t.me/userinfobot) |
| `TELEGRAM_API`, `TELEGRAM_HASH` | [my.telegram.org](https://my.telegram.org), di bagian *API development tools* |

**Windows:** buka [RMLX-Setup.exe](https://rmlx.mysterysd.in/RMLX-Setup.exe), atau jalankan ini di PowerShell:

```powershell
irm https://rmlx.mysterysd.in/install.ps1 | iex
```

**Linux:** Intel atau AMD 64-bit, di terminal:

```bash
curl -fsSL https://rmlx.mysterysd.in/install.sh | bash
```

Lalu kirim `/start` ke bot Anda. Pemasangan manual, pembaruan, dan cara memeriksa unduhan ada di [panduan instalasi](../install.md).

> [!TIP]
> Banyak bot di satu server? [RView](https://github.com/SilentDemonSD/RView) memasang dan mengelola semuanya.

## Fitur

<details>
<summary><b>Unduhan</b></summary>

- Tautan langsung, situs yt-dlp dengan menu ukuran, Google Drive, MEGA, rclone, file dan tautan Telegram
- JDownloader, Usenet lewat SABnzbd, Seedr, serta MediaFire, Gofile, TeraBox, dan lainnya lewat plugin
- AllDebrid, Real-Debrid, dan Debrid-Link lewat plugin
- Banyak tautan dalam satu pesan, daftar dari file teks, atau beberapa tautan ke satu folder

</details>

<details>
<summary><b>Torrent</b></summary>

- Mesin bawaan untuk magnet dan file `.torrent`; qBittorrent dan aria2 opsional
- Torrent yang lebih besar dari ruang disk kosong, di-leech beberapa file sekaligus
- Pilih file sebelum mengunduh, lakukan seeding setelahnya
- Cari di situs torrent

</details>

<details>
<summary><b>Unggah ke Telegram</b></summary>

- File hingga 2 GB, atau 4 GB dengan sesi Premium; file yang lebih besar dibagi
- Caption, awalan, akhiran, dan thumbnail sendiri; sebagai media atau dokumen
- Album, MediaInfo, salinan ke chat Anda dan ke chat pribadi

</details>

<details>
<summary><b>Cloud dan hosting file</b></summary>

- Google Drive, cloud rclone apa pun, YouTube, serta Gofile, PixelDrain, dan lainnya lewat plugin
- Salin antar cloud atau chat tanpa mengunduh
- Cari, hitung, dan hapus di Google Drive, serta atur unggahan per kategori

</details>

<details>
<summary><b>File dan media</b></summary>

- Zip dan ekstrak dengan kata sandi, gabung dan bagi
- Aturan ganti nama, metadata, tangkapan layar, video contoh, thumbnail
- Konversi audio dan video, atau jalankan perintah FFmpeg sendiri

</details>

<details>
<summary><b>Web dan API</b></summary>

- Panel lengkap di browser, terang atau gelap
- Tonton file di browser sementara file tetap di Telegram
- Token akses untuk alat Anda, hanya dengan hak yang Anda pilih

</details>

<details>
<summary><b>Kontrol</b></summary>

- Antrean, batas ukuran, dan batas harian, untuk bot dan tiap pengguna
- Pengaturan sendiri untuk tiap pengguna, dengan ekspor dan impor
- Feed RSS dengan filter, dan tugas yang berlanjut setelah dimulai ulang
- Pemilik, pengguna sudo, chat dan topik yang diizinkan, kanal wajib

</details>

<details>
<summary><b>Keamanan</b></summary>

- Plugin berjalan di sandbox dengan akses yang Anda setujui saja
- Pembaruan harus bertanda tangan, dan `rmlx rollback` kembali satu versi
- Rahasia di MongoDB bisa dienkripsi dengan kunci Anda sendiri

</details>

## Mengapa RMLX

<img src="../assets/rmlx-vs-wzmlx.png" alt="RMLX dibanding WZML-X. Memori saat diam: 28 MB dibanding 134 MB. Waktu mulai: 0,13 s dibanding 1,1 s. Ukuran di disk: 96 MB dibanding 460 MB.">

[Cara pengukurannya](../performance.md)

## Panel web

Semuanya dari browser: unduhan, pencarian, cloud, feed, pengaturan, pengguna, dan plugin.

<img src="../assets/web/tasks.png" alt="Halaman Downloads di panel web dengan tiga unduhan yang berjalan">

Taruh ini di bagian paling atas `config.toml`, mulai ulang, lalu buka <http://localhost:8080>:

```toml
PORT = 8080
BASE_URL = "http://localhost:8080"
WEB_ACCESS_PASSWORD = "a long password"
```

## Migrasi

1. Hentikan WZML-X. Pakai `BOT_TOKEN`, `OWNER_ID`, dan `DATABASE_URL` yang sama.
2. Jalankan `rmlx migrate --dry-run` untuk melihat apa yang akan diimpor.
3. Jalankan RMLX.

RMLX hanya membaca database lama, jadi Anda bisa kembali kapan saja. Lihat [apa yang berbeda](../release-notes/1.0.0.md).

## Dokumentasi

[Instalasi dan pembaruan](../install.md) · [Semua pengaturan](../config.md) · [Catatan rilis](../release-notes/1.0.0.md) · [Membuat plugin](../plugins.md)

> [!IMPORTANT]
> Jaga kerahasiaan `config.toml` dan folder `data/`: isinya token bot dan pengaturan Anda.

[AGPL-3.0-only](../../LICENSE). Crate plugin berlisensi MIT atau Apache-2.0, jadi plugin boleh memakai lisensi apa pun.
