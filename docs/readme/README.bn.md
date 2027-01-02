<div align="center">

<img src="../assets/rmlx.png" alt="RMLX: Mirror. Leech. Anywhere.">

### আপনার চেনা WZML-X, Rust-এ একদম শুরু থেকে নতুন করে তৈরি

[![Release](https://img.shields.io/github/v/release/SilentDemonSD/RMLX?style=for-the-badge&labelColor=140A06&color=F4511E)](https://github.com/SilentDemonSD/RMLX/releases/latest) [![License](https://img.shields.io/badge/License-AGPL--3.0-F4511E?style=for-the-badge&labelColor=140A06)](../../LICENSE) [![Telegram](https://img.shields.io/badge/Telegram-Community-F4511E?style=for-the-badge&labelColor=140A06&logo=telegram&logoColor=white)](https://t.me/WZML_X)

[English](../../README.md) · [हिन्दी](README.hi.md) · **বাংলা** · [Bahasa Indonesia](README.id.md) · [Español](README.es.md) · [Português](README.pt-BR.md) · [Русский](README.ru.md) · [العربية](README.ar.md) · [简体中文](README.zh-CN.md)

</div>

> [!NOTE]
> এটি অনুবাদ। সবচেয়ে নতুন তথ্য [ইংরেজি README](../../README.md)-তে আছে।

RMLX একটি Telegram বট, যা প্রায় যেকোনো জায়গা থেকে ডাউনলোড করে, ফাইল প্রসেস করে এবং Telegram বা আপনার ক্লাউডে পাঠায়। এটি [WZML-X](https://github.com/SilentDemonSD/WZML-X)-এর পরের ধাপ: Windows ও Linux-এর জন্য একটি হালকা প্রোগ্রাম।

<img src="../assets/telegram.png" alt="বটের তিনটি মেসেজ: চলমান টাস্ক, ফাইলসহ শেষ হওয়া লিচ, এবং সেটিংস মেনু">

## ইনস্টল

আপনার চারটি মান লাগবে:

| | কোথায় পাবেন |
|:--|:--|
| `BOT_TOKEN` | [@BotFather](https://t.me/BotFather)-কে `/newbot` পাঠান |
| `OWNER_ID` | আপনার নিজের Telegram id, [@userinfobot](https://t.me/userinfobot) থেকে |
| `TELEGRAM_API`, `TELEGRAM_HASH` | [my.telegram.org](https://my.telegram.org), *API development tools*-এর ভেতরে |

**Windows:** [RMLX-Setup.exe](https://rmlx.mysterysd.in/RMLX-Setup.exe) খুলুন, অথবা PowerShell-এ এটি চালান:

```powershell
irm https://rmlx.mysterysd.in/install.ps1 | iex
```

**Linux:** ৬৪-বিট Intel বা AMD, টার্মিনালে:

```bash
curl -fsSL https://rmlx.mysterysd.in/install.sh | bash
```

তারপর আপনার বটকে `/start` পাঠান। হাতে সেটআপ, আপডেট ও ডাউনলোড যাচাই [ইনস্টল গাইডে](../install.md) আছে।

> [!TIP]
> এক সার্ভারে অনেক বট? [RView](https://github.com/SilentDemonSD/RView) সবগুলো ইনস্টল ও পরিচালনা করে।

## সুবিধা

<details>
<summary><b>ডাউনলোড</b></summary>

- ডাইরেক্ট লিংক, সাইজ মেনুসহ yt-dlp সাইট, Google Drive, MEGA, rclone, Telegram ফাইল ও লিংক
- JDownloader, SABnzbd দিয়ে Usenet, Seedr, এবং প্লাগইন দিয়ে MediaFire, Gofile, TeraBox ইত্যাদি
- প্লাগইন দিয়ে AllDebrid, Real-Debrid ও Debrid-Link
- এক মেসেজে অনেক লিংক, টেক্সট ফাইল থেকে তালিকা, বা কয়েকটি লিংক এক ফোল্ডারে

</details>

<details>
<summary><b>টরেন্ট</b></summary>

- ম্যাগনেট ও `.torrent` ফাইলের জন্য ভেতরেই ইঞ্জিন; qBittorrent ও aria2 ঐচ্ছিক
- খালি ডিস্কের চেয়ে বড় টরেন্ট, কয়েকটি করে ফাইলে লিচ
- ডাউনলোডের আগে ফাইল বাছাই, পরে সিড
- টরেন্ট সাইটে সার্চ

</details>

<details>
<summary><b>Telegram আপলোড</b></summary>

- 2 GB পর্যন্ত ফাইল, Premium সেশনে 4 GB; আরও বড় ফাইল ভাগ করা হয়
- নিজের ক্যাপশন, প্রিফিক্স, সাফিক্স ও থাম্বনেইল; মিডিয়া বা ডকুমেন্ট হিসেবে
- অ্যালবাম, MediaInfo, আপনার চ্যাট ও ব্যক্তিগত চ্যাটে কপি

</details>

<details>
<summary><b>ক্লাউড ও ফাইল হোস্ট</b></summary>

- Google Drive, যেকোনো rclone ক্লাউড, YouTube, এবং প্লাগইন দিয়ে Gofile, PixelDrain ইত্যাদি
- ডাউনলোড না করেই ক্লাউড বা চ্যাটের মধ্যে কপি
- Google Drive-এ সার্চ, গণনা ও ডিলিট, এবং ক্যাটাগরি অনুযায়ী আপলোড

</details>

<details>
<summary><b>ফাইল ও মিডিয়া</b></summary>

- পাসওয়ার্ডসহ জিপ ও এক্সট্র্যাক্ট, জোড়া দেওয়া ও ভাগ করা
- নাম বদলের নিয়ম, মেটাডেটা, স্ক্রিনশট, স্যাম্পল ভিডিও, থাম্বনেইল
- অডিও ও ভিডিও রূপান্তর, বা নিজের FFmpeg কমান্ড

</details>

<details>
<summary><b>ওয়েব ও API</b></summary>

- ব্রাউজারে পুরো প্যানেল, লাইট বা ডার্ক
- Telegram-এ থাকা ফাইল ব্রাউজারেই দেখুন
- আপনার টুলের জন্য টোকেন, শুধু আপনার বেছে নেওয়া অধিকারসহ

</details>

<details>
<summary><b>নিয়ন্ত্রণ</b></summary>

- কিউ, সাইজ ও দৈনিক সীমা, বট ও প্রতি ব্যবহারকারীর জন্য
- প্রত্যেকের নিজের সেটিংস, এক্সপোর্ট ও ইমপোর্টসহ
- ফিল্টারসহ RSS ফিড, এবং রিস্টার্টের পরেও চলতে থাকা টাস্ক
- ওনার, sudo ব্যবহারকারী, অনুমোদিত চ্যাট ও টপিক, বাধ্যতামূলক চ্যানেল

</details>

<details>
<summary><b>নিরাপত্তা</b></summary>

- প্লাগইন স্যান্ডবক্সে চলে, শুধু আপনার দেওয়া অনুমতি নিয়ে
- আপডেট সাইন করা হতে হবে, আর `rmlx rollback` এক সংস্করণ পেছনে ফেরায়
- MongoDB-র গোপন তথ্য নিজের key দিয়ে এনক্রিপ্ট করা যায়

</details>

## কেন RMLX

<img src="../assets/rmlx-vs-wzmlx.png" alt="RMLX ও WZML-X-এর তুলনা। অলস অবস্থায় মেমোরি: 28 MB বনাম 134 MB। চালু হওয়ার সময়: 0.13 s বনাম 1.1 s। ডিস্কে আকার: 96 MB বনাম 460 MB।">

[কীভাবে মাপা হয়েছে](../performance.md)

## ওয়েব প্যানেল

সবকিছু ব্রাউজার থেকে: ডাউনলোড, সার্চ, ক্লাউড, ফিড, সেটিংস, ব্যবহারকারী ও প্লাগইন।

<img src="../assets/web/tasks.png" alt="ওয়েব প্যানেলের Downloads পেজ, তিনটি চলমান ডাউনলোডসহ">

এগুলো `config.toml`-এর একদম ওপরে রাখুন, রিস্টার্ট করুন এবং <http://localhost:8080> খুলুন:

```toml
PORT = 8080
BASE_URL = "http://localhost:8080"
WEB_ACCESS_PASSWORD = "a long password"
```

## মাইগ্রেশন

1. WZML-X বন্ধ করুন। একই `BOT_TOKEN`, `OWNER_ID` ও `DATABASE_URL` রাখুন।
2. কী ইমপোর্ট হবে দেখতে `rmlx migrate --dry-run` চালান।
3. RMLX চালু করুন।

RMLX পুরোনো ডেটাবেস শুধু পড়ে, তাই যেকোনো সময় ফিরে যেতে পারবেন। দেখুন [কী কী আলাদাভাবে কাজ করে](../release-notes/1.0.0.md)।

## ডকুমেন্টেশন

[ইনস্টল ও আপডেট](../install.md) · [সব সেটিং](../config.md) · [রিলিজ নোট](../release-notes/1.0.0.md) · [প্লাগইন লিখুন](../plugins.md)

> [!IMPORTANT]
> `config.toml` ও `data/` ফোল্ডার গোপন রাখুন: এতে আপনার বট টোকেন ও সেটিংস আছে।

[AGPL-3.0-only](../../LICENSE)। প্লাগইন ক্রেটগুলো MIT বা Apache-2.0, তাই প্লাগইন যেকোনো লাইসেন্সে হতে পারে।
