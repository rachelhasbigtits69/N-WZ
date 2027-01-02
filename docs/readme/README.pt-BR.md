<div align="center">

<img src="../assets/rmlx.png" alt="RMLX: Mirror. Leech. Anywhere.">

### O WZML-X que você conhece, refeito do zero em Rust

[![Release](https://img.shields.io/github/v/release/SilentDemonSD/RMLX?style=for-the-badge&labelColor=140A06&color=F4511E)](https://github.com/SilentDemonSD/RMLX/releases/latest) [![License](https://img.shields.io/badge/License-AGPL--3.0-F4511E?style=for-the-badge&labelColor=140A06)](../../LICENSE) [![Telegram](https://img.shields.io/badge/Telegram-Community-F4511E?style=for-the-badge&labelColor=140A06&logo=telegram&logoColor=white)](https://t.me/WZML_X)

[English](../../README.md) · [हिन्दी](README.hi.md) · [বাংলা](README.bn.md) · [Bahasa Indonesia](README.id.md) · [Español](README.es.md) · **Português** · [Русский](README.ru.md) · [العربية](README.ar.md) · [简体中文](README.zh-CN.md)

</div>

> [!NOTE]
> Esta é uma tradução. A versão mais recente é o [README em inglês](../../README.md).

RMLX é um bot do Telegram que baixa de quase qualquer lugar, processa seus arquivos e os envia para o Telegram ou para a sua nuvem. É o próximo passo do [WZML-X](https://github.com/SilentDemonSD/WZML-X): um único programa leve, para Windows e Linux.

<img src="../assets/telegram.png" alt="Três mensagens do bot: uma tarefa em andamento, um leech concluído com seus arquivos e o menu de configurações">

## Instalação

Você precisa de quatro valores:

| | Onde conseguir |
|:--|:--|
| `BOT_TOKEN` | envie `/newbot` para o [@BotFather](https://t.me/BotFather) |
| `OWNER_ID` | seu próprio id do Telegram, com o [@userinfobot](https://t.me/userinfobot) |
| `TELEGRAM_API`, `TELEGRAM_HASH` | [my.telegram.org](https://my.telegram.org), em *API development tools* |

**Windows:** abra o [RMLX-Setup.exe](https://rmlx.mysterysd.in/RMLX-Setup.exe) ou execute isto no PowerShell:

```powershell
irm https://rmlx.mysterysd.in/install.ps1 | iex
```

**Linux:** Intel ou AMD de 64 bits, em um terminal:

```bash
curl -fsSL https://rmlx.mysterysd.in/install.sh | bash
```

Depois envie `/start` ao seu bot. Instalação manual, atualizações e como verificar um download estão no [guia de instalação](../install.md).

> [!TIP]
> Muitos bots em um servidor? O [RView](https://github.com/SilentDemonSD/RView) instala e gerencia todos.

## Recursos

<details>
<summary><b>Downloads</b></summary>

- Links diretos, sites do yt-dlp com menu de tamanhos, Google Drive, MEGA, rclone, arquivos e links do Telegram
- JDownloader, Usenet pelo SABnzbd, Seedr, e MediaFire, Gofile, TeraBox e outros por um plugin
- AllDebrid, Real-Debrid e Debrid-Link por plugins
- Vários links em uma mensagem, uma lista em arquivo de texto ou vários links em uma só pasta

</details>

<details>
<summary><b>Torrents</b></summary>

- Motor embutido para magnets e arquivos `.torrent`; qBittorrent e aria2 são opcionais
- Torrents maiores que o espaço livre, enviados alguns arquivos por vez
- Escolha os arquivos antes de baixar e semeie depois
- Busca em sites de torrents

</details>

<details>
<summary><b>Envio ao Telegram</b></summary>

- Arquivos de até 2 GB, ou 4 GB com uma sessão Premium; os maiores são divididos
- Sua própria legenda, prefixo, sufixo e miniatura; como mídia ou documento
- Álbuns, MediaInfo, cópias para seus chats e para o chat privado

</details>

<details>
<summary><b>Nuvens e sites de arquivos</b></summary>

- Google Drive, qualquer nuvem do rclone, YouTube, e Gofile, PixelDrain e outros por plugins
- Copie entre nuvens ou chats sem baixar
- Busque, conte e apague no Google Drive, e organize os envios por categoria

</details>

<details>
<summary><b>Arquivos e mídia</b></summary>

- Compactar e extrair com senha, juntar e dividir
- Regras de nomes, metadados, capturas de tela, vídeos de amostra, miniaturas
- Converta áudio e vídeo, ou use seus próprios comandos do FFmpeg

</details>

<details>
<summary><b>Web e API</b></summary>

- Um painel completo no navegador, claro ou escuro
- Assista aos arquivos no navegador enquanto eles ficam no Telegram
- Tokens para suas ferramentas, só com os direitos que você escolher

</details>

<details>
<summary><b>Controle</b></summary>

- Filas, limites de tamanho e limites diários, para o bot e para cada usuário
- Configurações próprias para cada usuário, com exportação e importação
- Feeds RSS com filtros e tarefas que continuam após reiniciar
- Dono, usuários sudo, chats e tópicos permitidos, canais obrigatórios

</details>

<details>
<summary><b>Segurança</b></summary>

- Os plugins rodam isolados e só com o acesso que você aprova
- As atualizações precisam ser assinadas, e `rmlx rollback` volta uma versão
- Os segredos no MongoDB podem ser criptografados com a sua chave

</details>

## Por que RMLX

<img src="../assets/rmlx-vs-wzmlx.png" alt="RMLX comparado ao WZML-X. Memória em repouso: 28 MB contra 134 MB. Tempo de início: 0,13 s contra 1,1 s. Tamanho em disco: 96 MB contra 460 MB.">

[Como isso foi medido](../performance.md)

## Painel web

Tudo pelo navegador: downloads, busca, nuvem, feeds, configurações, usuários e plugins.

<img src="../assets/web/tasks.png" alt="A página Downloads do painel web com três downloads em andamento">

Coloque isto no início do `config.toml`, reinicie e abra <http://localhost:8080>:

```toml
PORT = 8080
BASE_URL = "http://localhost:8080"
WEB_ACCESS_PASSWORD = "a long password"
```

## Migração

1. Pare o WZML-X. Mantenha os mesmos `BOT_TOKEN`, `OWNER_ID` e `DATABASE_URL`.
2. Execute `rmlx migrate --dry-run` para ver o que será importado.
3. Inicie o RMLX.

O RMLX só lê o banco de dados antigo, então você pode voltar quando quiser. Veja [o que funciona diferente](../release-notes/1.0.0.md).

## Documentação

[Instalar e atualizar](../install.md) · [Todas as configurações](../config.md) · [Notas da versão](../release-notes/1.0.0.md) · [Criar um plugin](../plugins.md)

> [!IMPORTANT]
> Mantenha o `config.toml` e a pasta `data/` em segredo: eles guardam o token do bot e suas configurações.

[AGPL-3.0-only](../../LICENSE). Os crates de plugins são MIT ou Apache-2.0, então um plugin pode ter qualquer licença.
