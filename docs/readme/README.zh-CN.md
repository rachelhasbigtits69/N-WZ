<div align="center">

<img src="../assets/rmlx.png" alt="RMLX: Mirror. Leech. Anywhere.">

### 你熟悉的 WZML-X，用 Rust 从零重写

[![Release](https://img.shields.io/github/v/release/SilentDemonSD/RMLX?style=for-the-badge&labelColor=140A06&color=F4511E)](https://github.com/SilentDemonSD/RMLX/releases/latest) [![License](https://img.shields.io/badge/License-AGPL--3.0-F4511E?style=for-the-badge&labelColor=140A06)](../../LICENSE) [![Telegram](https://img.shields.io/badge/Telegram-Community-F4511E?style=for-the-badge&labelColor=140A06&logo=telegram&logoColor=white)](https://t.me/WZML_X)

[English](../../README.md) · [हिन्दी](README.hi.md) · [বাংলা](README.bn.md) · [Bahasa Indonesia](README.id.md) · [Español](README.es.md) · [Português](README.pt-BR.md) · [Русский](README.ru.md) · [العربية](README.ar.md) · **简体中文**

</div>

> [!NOTE]
> 本页为翻译版本，最新内容请以[英文 README](../../README.md) 为准。

RMLX 是一个 Telegram 机器人：几乎可以从任何地方下载，处理你的文件，再发送到 Telegram 或你的网盘。它是 [WZML-X](https://github.com/SilentDemonSD/WZML-X) 的下一步：一个轻量程序，支持 Windows 和 Linux。

<img src="../assets/telegram.png" alt="机器人的三条消息：进行中的任务、已完成的 leech 及其文件、设置菜单">

## 安装

你需要四个值：

| | 获取方式 |
|:--|:--|
| `BOT_TOKEN` | 向 [@BotFather](https://t.me/BotFather) 发送 `/newbot` |
| `OWNER_ID` | 你自己的 Telegram id，可从 [@userinfobot](https://t.me/userinfobot) 获取 |
| `TELEGRAM_API`, `TELEGRAM_HASH` | [my.telegram.org](https://my.telegram.org) 的 *API development tools* 页面 |

**Windows:** 打开 [RMLX-Setup.exe](https://rmlx.mysterysd.in/RMLX-Setup.exe)，或在 PowerShell 中运行：

```powershell
irm https://rmlx.mysterysd.in/install.ps1 | iex
```

**Linux:** 64 位 Intel 或 AMD，在终端中运行：

```bash
curl -fsSL https://rmlx.mysterysd.in/install.sh | bash
```

然后向你的机器人发送 `/start`。手动安装、更新和校验下载见[安装指南](../install.md)。

> [!TIP]
> 一台服务器上有多个机器人？[RView](https://github.com/SilentDemonSD/RView) 可以安装并管理它们。

## 功能

<details>
<summary><b>下载</b></summary>

- 直链、带清晰度菜单的 yt-dlp 网站、Google Drive、MEGA、rclone、Telegram 文件和链接
- JDownloader、通过 SABnzbd 使用 Usenet、Seedr，以及通过插件支持 MediaFire、Gofile、TeraBox 等
- 通过插件支持 AllDebrid、Real-Debrid 和 Debrid-Link
- 一条消息包含多个链接、从文本文件读取列表，或将多个链接放入同一文件夹

</details>

<details>
<summary><b>种子</b></summary>

- 内置引擎支持磁力链接和 `.torrent` 文件；qBittorrent 和 aria2 为可选
- 种子大于剩余磁盘空间时，每次发送几个文件
- 下载前选择文件，下载后做种
- 在种子网站上搜索

</details>

<details>
<summary><b>上传到 Telegram</b></summary>

- 文件最大 2 GB，使用 Premium 会话可达 4 GB；更大的文件会分卷
- 自定义说明、前缀、后缀和缩略图；以媒体或文档形式发送
- 相册、MediaInfo，并可复制到你的聊天和私聊

</details>

<details>
<summary><b>网盘和文件托管</b></summary>

- Google Drive、任意 rclone 网盘、YouTube，以及通过插件支持 Gofile、PixelDrain 等
- 无需下载即可在网盘或聊天之间复制
- 在 Google Drive 中搜索、统计和删除，并按分类存放

</details>

<details>
<summary><b>文件和媒体</b></summary>

- 带密码的压缩和解压、合并和分卷
- 重命名规则、元数据、截图、示例视频、缩略图
- 转换音频和视频，或运行你自己的 FFmpeg 命令

</details>

<details>
<summary><b>网页和 API</b></summary>

- 浏览器中的完整面板，支持浅色和深色
- 在浏览器中观看保存在 Telegram 的文件
- 为你的工具创建只含所选权限的访问令牌

</details>

<details>
<summary><b>管理</b></summary>

- 队列、大小限制和每日限制，可针对机器人和每个用户
- 每个用户都有自己的设置，支持导出和导入
- 带过滤器的 RSS 订阅，任务可在重启后继续
- 所有者、sudo 用户、允许的聊天和话题、必须加入的频道

</details>

<details>
<summary><b>安全</b></summary>

- 插件在沙盒中运行，只拥有你批准的权限
- 更新必须经过签名，`rmlx rollback` 可退回上一个版本
- MongoDB 中的机密信息可用你自己的密钥加密

</details>

## 为什么选择 RMLX

<img src="../assets/rmlx-vs-wzmlx.png" alt="RMLX 与 WZML-X 对比。空闲内存：28 MB 对 134 MB。启动时间：0.13 秒对 1.1 秒。磁盘占用：96 MB 对 460 MB。">

[测量方法](../performance.md)

## 网页面板

在浏览器中完成一切：下载、搜索、网盘、订阅、设置、用户和插件。

<img src="../assets/web/tasks.png" alt="网页面板的 Downloads 页面，有三个正在进行的下载">

把以下内容放在 `config.toml` 最上方，重启后打开 <http://localhost:8080>：

```toml
PORT = 8080
BASE_URL = "http://localhost:8080"
WEB_ACCESS_PASSWORD = "a long password"
```

## 迁移

1. 停止 WZML-X，保留原来的 `BOT_TOKEN`、`OWNER_ID` 和 `DATABASE_URL`。
2. 运行 `rmlx migrate --dry-run`，查看将导入的内容。
3. 启动 RMLX。

RMLX 只读取旧数据库，因此你随时可以退回。请看[有哪些不同](../release-notes/1.0.0.md)。

## 文档

[安装与更新](../install.md) · [全部设置](../config.md) · [版本说明](../release-notes/1.0.0.md) · [编写插件](../plugins.md)

> [!IMPORTANT]
> 请勿公开 `config.toml` 和 `data/` 文件夹：其中有你的机器人令牌和设置。

[AGPL-3.0-only](../../LICENSE)。插件 crate 采用 MIT 或 Apache-2.0，因此插件可以使用任何许可证。
