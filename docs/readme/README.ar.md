<div align="center">

<img src="../assets/rmlx.png" alt="RMLX: Mirror. Leech. Anywhere.">

<h3 dir="rtl">‏WZML-X الذي تعرفه، أُعيد بناؤه من الصفر بلغة Rust</h3>

[![Release](https://img.shields.io/github/v/release/SilentDemonSD/RMLX?style=for-the-badge&labelColor=140A06&color=F4511E)](https://github.com/SilentDemonSD/RMLX/releases/latest) [![License](https://img.shields.io/badge/License-AGPL--3.0-F4511E?style=for-the-badge&labelColor=140A06)](../../LICENSE) [![Telegram](https://img.shields.io/badge/Telegram-Community-F4511E?style=for-the-badge&labelColor=140A06&logo=telegram&logoColor=white)](https://t.me/WZML_X)

[English](../../README.md) · [हिन्दी](README.hi.md) · [বাংলা](README.bn.md) · [Bahasa Indonesia](README.id.md) · [Español](README.es.md) · [Português](README.pt-BR.md) · [Русский](README.ru.md) · **العربية** · [简体中文](README.zh-CN.md)

</div>

<div dir="rtl">

> هذه ترجمة. أحدث نسخة هي [README بالإنجليزية](../../README.md).

‏RMLX بوت تيليجرام يُنزّل من أي مكان تقريبًا، ويعالج ملفاتك، ثم يرسلها إلى تيليجرام أو إلى سحابتك. وهو الخطوة التالية بعد [WZML-X](https://github.com/SilentDemonSD/WZML-X): برنامج واحد خفيف لنظامي Windows و Linux.

<img src="../assets/telegram.png" alt="ثلاث رسائل من البوت: مهمة جارية، ومهمة leech مكتملة مع ملفاتها، وقائمة الإعدادات">

## التثبيت

تحتاج إلى أربع قيم:

| | من أين تحصل عليها |
|:--|:--|
| <code dir="ltr">BOT_TOKEN</code> | أرسل <code dir="ltr">/newbot</code> إلى [&lrm;@BotFather](https://t.me/BotFather) |
| <code dir="ltr">OWNER_ID</code> | معرّفك الرقمي في تيليجرام، من [&lrm;@userinfobot](https://t.me/userinfobot) |
| <code dir="ltr">TELEGRAM_API</code>, <code dir="ltr">TELEGRAM_HASH</code> | [my.telegram.org](https://my.telegram.org)، ضمن *API development tools* |

**Windows:** افتح [RMLX-Setup.exe](https://rmlx.mysterysd.in/RMLX-Setup.exe)، أو شغّل هذا في PowerShell:

</div>

```powershell
irm https://rmlx.mysterysd.in/install.ps1 | iex
```

<div dir="rtl">

**Linux:** معالج Intel أو AMD بمعمارية 64 بت، في الطرفية:

</div>

```bash
curl -fsSL https://rmlx.mysterysd.in/install.sh | bash
```

<div dir="rtl">

بعدها أرسل <code dir="ltr">/start</code> إلى البوت. التثبيت اليدوي والتحديث والتحقق من الملفات في [دليل التثبيت](../install.md).

> بوتات كثيرة على خادم واحد؟ يثبّتها [RView](https://github.com/SilentDemonSD/RView) ويديرها كلها.

## المزايا

<details>
<summary><b>التنزيل</b></summary>

- روابط مباشرة، ومواقع yt-dlp مع قائمة أحجام، و Google Drive و MEGA و rclone، وملفات تيليجرام وروابطه
- ‏JDownloader، و Usenet عبر SABnzbd، و Seedr، ومواقع MediaFire و Gofile و TeraBox وغيرها عبر إضافة
- ‏AllDebrid و Real-Debrid و Debrid-Link عبر الإضافات
- روابط كثيرة في رسالة واحدة، أو قائمة من ملف نصي، أو عدة روابط في مجلد واحد

</details>

<details>
<summary><b>التورنت</b></summary>

- محرك مدمج لروابط magnet وملفات <code dir="ltr">.torrent</code>، و qBittorrent و aria2 اختياريان
- تورنت أكبر من المساحة الفارغة، يُرسَل بضعة ملفات في كل مرة
- اختر الملفات قبل التنزيل، وشاركها بعده
- البحث في مواقع التورنت

</details>

<details>
<summary><b>الرفع إلى تيليجرام</b></summary>

- ملفات حتى 2 GB، أو 4 GB مع جلسة Premium، والملفات الأكبر تُقسَّم
- وصف وبادئة ولاحقة وصورة مصغّرة من اختيارك، كوسائط أو كمستند
- ألبومات، و MediaInfo، ونسخ إلى محادثاتك وإلى محادثتك الخاصة

</details>

<details>
<summary><b>السحابات ومواقع الملفات</b></summary>

- ‏Google Drive، وأي سحابة rclone، و YouTube، و Gofile و PixelDrain وغيرها عبر الإضافات
- النسخ بين السحابات أو المحادثات دون تنزيل
- البحث والعدّ والحذف في Google Drive، وترتيب الملفات حسب الفئة

</details>

<details>
<summary><b>الملفات والوسائط</b></summary>

- ضغط وفك ضغط بكلمة مرور، ودمج وتقسيم
- قواعد إعادة التسمية، والبيانات الوصفية، ولقطات الشاشة، ومقاطع العينة، والصور المصغّرة
- تحويل الصوت والفيديو، أو تشغيل أوامر FFmpeg الخاصة بك

</details>

<details>
<summary><b>الويب و API</b></summary>

- لوحة كاملة في المتصفح، فاتحة أو داكنة
- شاهد الملفات في المتصفح وهي محفوظة في تيليجرام
- رموز وصول لأدواتك بالصلاحيات التي تختارها فقط

</details>

<details>
<summary><b>التحكم</b></summary>

- طوابير وحدود للحجم وحدود يومية، للبوت ولكل مستخدم
- إعدادات خاصة لكل مستخدم مع التصدير والاستيراد
- خلاصات RSS مع مرشّحات، ومهام تستمر بعد إعادة التشغيل
- المالك، ومستخدمو sudo، والمحادثات والمواضيع المسموح بها، والقنوات الإلزامية

</details>

<details>
<summary><b>الأمان</b></summary>

- تعمل الإضافات في بيئة معزولة وبالصلاحيات التي توافق عليها فقط
- يجب أن تكون التحديثات موقّعة، ويعيدك <code dir="ltr">rmlx rollback</code> إصدارًا واحدًا
- يمكن تشفير الأسرار في MongoDB بمفتاحك الخاص

</details>

## لماذا RMLX

<img src="../assets/rmlx-vs-wzmlx.png" alt="مقارنة RMLX مع WZML-X. الذاكرة في وضع الخمول: 28 MB مقابل 134 MB. زمن البدء: 0.13 ثانية مقابل 1.1 ثانية. الحجم على القرص: 96 MB مقابل 460 MB.">

[كيف تم القياس](../performance.md)

## لوحة الويب

كل شيء من المتصفح: التنزيلات والبحث والسحابة والخلاصات والإعدادات والمستخدمون والإضافات.

<img src="../assets/web/tasks.png" alt="صفحة Downloads في لوحة الويب مع ثلاثة تنزيلات جارية">

ضع هذه الأسطر في أعلى <code dir="ltr">config.toml</code>، ثم أعد التشغيل وافتح <http://localhost:8080>:

</div>

```toml
PORT = 8080
BASE_URL = "http://localhost:8080"
WEB_ACCESS_PASSWORD = "a long password"
```

<div dir="rtl">

## الترحيل

1. أوقف WZML-X. احتفظ بنفس <code dir="ltr">BOT_TOKEN</code> و <code dir="ltr">OWNER_ID</code> و <code dir="ltr">DATABASE_URL</code>.
2. شغّل <code dir="ltr">rmlx migrate --dry-run</code> لترى ما سيُستورد.
3. شغّل RMLX.

يقرأ RMLX قاعدة البيانات القديمة فقط، لذلك يمكنك الرجوع في أي وقت. اطّلع على [ما يعمل بشكل مختلف](../release-notes/1.0.0.md).

## التوثيق

[التثبيت والتحديث](../install.md) · [كل الإعدادات](../config.md) · [ملاحظات الإصدار](../release-notes/1.0.0.md) · [كتابة إضافة](../plugins.md)

> أبقِ <code dir="ltr">config.toml</code> ومجلد <code dir="ltr">data/</code> خاصين بك: فيهما رمز البوت وإعداداتك.

[AGPL-3.0-only](../../LICENSE). حزم الإضافات برخصة MIT أو Apache-2.0، لذلك يمكن للإضافة أن تحمل أي رخصة.

</div>
