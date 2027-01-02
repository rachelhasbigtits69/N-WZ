<div align="center">

<img src="../assets/rmlx.png" alt="RMLX: Mirror. Leech. Anywhere.">

### आपका जाना-पहचाना WZML-X, Rust में शुरू से दोबारा बना

[![Release](https://img.shields.io/github/v/release/SilentDemonSD/RMLX?style=for-the-badge&labelColor=140A06&color=F4511E)](https://github.com/SilentDemonSD/RMLX/releases/latest) [![License](https://img.shields.io/badge/License-AGPL--3.0-F4511E?style=for-the-badge&labelColor=140A06)](../../LICENSE) [![Telegram](https://img.shields.io/badge/Telegram-Community-F4511E?style=for-the-badge&labelColor=140A06&logo=telegram&logoColor=white)](https://t.me/WZML_X)

[English](../../README.md) · **हिन्दी** · [বাংলা](README.bn.md) · [Bahasa Indonesia](README.id.md) · [Español](README.es.md) · [Português](README.pt-BR.md) · [Русский](README.ru.md) · [العربية](README.ar.md) · [简体中文](README.zh-CN.md)

</div>

> [!NOTE]
> यह अनुवाद है। सबसे नई जानकारी [अंग्रेज़ी README](../../README.md) में है।

RMLX एक Telegram बॉट है जो लगभग कहीं से भी डाउनलोड करता है, फ़ाइलों को प्रोसेस करता है और उन्हें Telegram या आपके क्लाउड पर भेजता है। यह [WZML-X](https://github.com/SilentDemonSD/WZML-X) का अगला कदम है: Windows और Linux के लिए एक हल्का प्रोग्राम।

<img src="../assets/telegram.png" alt="बॉट के तीन संदेश: चलता हुआ टास्क, फ़ाइलों के साथ पूरा हुआ लीच, और सेटिंग्स मेनू">

## इंस्टॉल

आपको चार मान चाहिए:

| | कहाँ से मिलेगा |
|:--|:--|
| `BOT_TOKEN` | [@BotFather](https://t.me/BotFather) को `/newbot` भेजें |
| `OWNER_ID` | आपकी अपनी Telegram id, [@userinfobot](https://t.me/userinfobot) से |
| `TELEGRAM_API`, `TELEGRAM_HASH` | [my.telegram.org](https://my.telegram.org), *API development tools* के अंदर |

**Windows:** [RMLX-Setup.exe](https://rmlx.mysterysd.in/RMLX-Setup.exe) खोलें, या PowerShell में यह चलाएँ:

```powershell
irm https://rmlx.mysterysd.in/install.ps1 | iex
```

**Linux:** 64-bit Intel या AMD, टर्मिनल में:

```bash
curl -fsSL https://rmlx.mysterysd.in/install.sh | bash
```

फिर अपने बॉट को `/start` भेजें। हाथ से सेटअप, अपडेट और डाउनलोड की जाँच [इंस्टॉल गाइड](../install.md) में है।

> [!TIP]
> एक सर्वर पर कई बॉट? [RView](https://github.com/SilentDemonSD/RView) सबको इंस्टॉल और मैनेज करता है।

## सुविधाएँ

<details>
<summary><b>डाउनलोड</b></summary>

- डायरेक्ट लिंक, साइज़ मेनू के साथ yt-dlp साइटें, Google Drive, MEGA, rclone, Telegram की फ़ाइलें और लिंक
- JDownloader, SABnzbd से Usenet, Seedr, और प्लगइन से MediaFire, Gofile, TeraBox आदि
- प्लगइन से AllDebrid, Real-Debrid और Debrid-Link
- एक संदेश में कई लिंक, टेक्स्ट फ़ाइल से सूची, या कई लिंक एक ही फ़ोल्डर में

</details>

<details>
<summary><b>टोरेंट</b></summary>

- मैग्नेट और `.torrent` फ़ाइलों के लिए अंदर ही बना इंजन; qBittorrent और aria2 वैकल्पिक
- खाली डिस्क से बड़े टोरेंट, थोड़ी-थोड़ी फ़ाइलों में लीच
- डाउनलोड से पहले फ़ाइलें चुनें, बाद में सीड करें
- टोरेंट साइटों पर सर्च

</details>

<details>
<summary><b>Telegram अपलोड</b></summary>

- 2 GB तक की फ़ाइलें, Premium सेशन से 4 GB तक; इससे बड़ी फ़ाइलें बाँटी जाती हैं
- अपना कैप्शन, प्रीफ़िक्स, सफ़िक्स और थंबनेल; मीडिया या डॉक्यूमेंट के रूप में
- एल्बम, MediaInfo, आपकी चैट और निजी चैट में कॉपी

</details>

<details>
<summary><b>क्लाउड और फ़ाइल होस्ट</b></summary>

- Google Drive, कोई भी rclone क्लाउड, YouTube, और प्लगइन से Gofile, PixelDrain आदि
- बिना डाउनलोड किए क्लाउड या चैट के बीच कॉपी
- Google Drive में सर्च, गिनती और डिलीट, और अपलोड को श्रेणी में रखना

</details>

<details>
<summary><b>फ़ाइलें और मीडिया</b></summary>

- पासवर्ड के साथ ज़िप और एक्सट्रैक्ट, जोड़ना और बाँटना
- नाम बदलने के नियम, मेटाडेटा, स्क्रीनशॉट, सैंपल वीडियो, थंबनेल
- ऑडियो और वीडियो बदलें, या अपने FFmpeg कमांड चलाएँ

</details>

<details>
<summary><b>वेब और API</b></summary>

- ब्राउज़र में पूरा पैनल, लाइट या डार्क
- Telegram में रखी फ़ाइलें ब्राउज़र में देखें
- अपने टूल के लिए टोकन, सिर्फ़ आपके चुने हुए अधिकारों के साथ

</details>

<details>
<summary><b>नियंत्रण</b></summary>

- कतार, साइज़ और रोज़ की सीमाएँ, बॉट के लिए और हर यूज़र के लिए
- हर यूज़र की अपनी सेटिंग्स, एक्सपोर्ट और इंपोर्ट के साथ
- फ़िल्टर वाले RSS फ़ीड, और रीस्टार्ट के बाद जारी रहने वाले टास्क
- ओनर, sudo यूज़र, अनुमति वाले चैट और टॉपिक, ज़रूरी चैनल

</details>

<details>
<summary><b>सुरक्षा</b></summary>

- प्लगइन सैंडबॉक्स में चलते हैं, सिर्फ़ आपकी दी हुई अनुमति के साथ
- अपडेट साइन किए हुए होने चाहिए, और `rmlx rollback` एक वर्शन पीछे ले जाता है
- MongoDB में रखी गोपनीय चीज़ें आपकी अपनी key से एन्क्रिप्ट हो सकती हैं

</details>

## RMLX क्यों

<img src="../assets/rmlx-vs-wzmlx.png" alt="RMLX और WZML-X की तुलना। खाली समय की मेमोरी: 28 MB बनाम 134 MB। शुरू होने का समय: 0.13 s बनाम 1.1 s। डिस्क पर आकार: 96 MB बनाम 460 MB।">

[यह कैसे मापा गया](../performance.md)

## वेब पैनल

सब कुछ ब्राउज़र से: डाउनलोड, सर्च, क्लाउड, फ़ीड, सेटिंग्स, यूज़र और प्लगइन।

<img src="../assets/web/tasks.png" alt="वेब पैनल का Downloads पेज, तीन चलते डाउनलोड के साथ">

इन्हें `config.toml` में सबसे ऊपर रखें, रीस्टार्ट करें और <http://localhost:8080> खोलें:

```toml
PORT = 8080
BASE_URL = "http://localhost:8080"
WEB_ACCESS_PASSWORD = "a long password"
```

## माइग्रेशन

1. WZML-X बंद करें। वही `BOT_TOKEN`, `OWNER_ID` और `DATABASE_URL` रखें।
2. क्या इंपोर्ट होगा, यह देखने के लिए `rmlx migrate --dry-run` चलाएँ।
3. RMLX शुरू करें।

RMLX पुराने डेटाबेस को सिर्फ़ पढ़ता है, इसलिए आप कभी भी वापस जा सकते हैं। देखें [क्या अलग काम करता है](../release-notes/1.0.0.md)।

## दस्तावेज़

[इंस्टॉल और अपडेट](../install.md) · [हर सेटिंग](../config.md) · [रिलीज़ नोट्स](../release-notes/1.0.0.md) · [प्लगइन लिखें](../plugins.md)

> [!IMPORTANT]
> `config.toml` और `data/` फ़ोल्डर निजी रखें: इनमें आपका बॉट टोकन और सेटिंग्स हैं।

[AGPL-3.0-only](../../LICENSE)। प्लगइन क्रेट MIT या Apache-2.0 हैं, इसलिए प्लगइन किसी भी लाइसेंस में हो सकता है।
