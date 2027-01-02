//! Private Files: upload, delete or create the fixed bot files, each name checked by `Core::put_bot_file`. `exists`,
//! `page`: which files are stored; `press`: upload, delete or create; `put`: stores or deletes; `accounts.zip` toggles
//! `USE_SERVICE_ACCOUNTS`.

use rmlx_types::OptionValue;
use tracing::warn;

use super::{View, answer, footer, key, keyed, refusal, time_left};
use crate::dispatch::handler::{HandlerError, Press};
use crate::ui::input::{self, Input, Wanted, wait};
use crate::ui::render::{Rendered, untold};

const FILES: [&str; 10] = [
    "config.toml",
    "token.pickle",
    "rclone.conf",
    "accounts.zip",
    "list_drives.txt",
    "shortener.txt",
    "categories.txt",
    "cookies.txt",
    "terabox.txt",
    ".netrc",
];
const LIMIT: u64 = 20 << 20;

async fn exists(v: &View<'_>, name: &str) -> bool {
    if name == "config.toml" {
        return tokio::fs::try_exists(name).await.unwrap_or(false);
    }
    v.ctx.core.bot_file(name).await.is_ok_and(|path| path.is_some())
}

async fn page(v: &View<'_>, action: &str) -> Rendered {
    let mut list = Vec::new();
    for name in FILES {
        let there = exists(v, name).await;
        list.push((name, Rendered::switched(v.t(if there { "saved" } else { "not_saved" }), there)));
    }
    let r = |title, hint| Rendered::title(v.t(title)).note(v.t(hint));
    match action {
        "pnew" => {
            let r = r("new_file", "send_text").example(v.t("file_example"));
            footer(v, r.fields(list), "priv", "")
        }
        "pedit" => footer(v, r("edit_file", "send_file").fields(list), "priv", ""),
        _ => {
            let r = Rendered::title(v.t("files")).fields(list);
            let r = keyed(r, [key(v.t("edit_file"), "pedit", ""), key(v.t("new_file"), "pnew", "")]);
            footer(v, r, "root", "")
        }
    }
}

pub(super) async fn press(v: &View<'_>, press: &Press) -> Result<(), HandlerError> {
    let action = press.data.action();
    if action != "priv" && input::refused(v.ctx, press).await? {
        return Ok(());
    }
    answer(v, press, "", false).await?;
    if action == "priv" {
        return v.show(press, &page(v, action).await).await;
    }
    let prompt = page(v, action).await;
    v.show(press, &time_left(v, prompt.clone())).await?;
    let done = match wait(v.ctx, press, Wanted::TextOrDocument, &prompt).await {
        Input::Ended => return Ok(()),
        Input::TimedOut => Ok(()),
        Input::Got(message) => match &message.document {
            Some(document) => {
                let name = document.name.clone().unwrap_or_default();
                let bytes = v.ctx.transport.download(message.at, LIMIT).await;
                if let Err(error) = v.ctx.transport.delete(message.at).await {
                    warn!(%error, "the uploaded file wasn't deleted");
                }
                match bytes {
                    Ok(bytes) => put(v, &name, Some(bytes)).await,
                    Err(error) => Err((name, untold(v.tr, &error))),
                }
            }
            None if action == "pnew" => {
                let (name, contents) = message.text.split_once('\n').unwrap_or((&message.text, ""));
                put(v, name.trim(), Some(contents.trim().as_bytes().to_vec())).await
            }
            None => put(v, message.text.trim(), None).await,
        },
    };
    let dashboard = page(v, "priv").await;
    let rendered = match done {
        Ok(()) => dashboard,
        Err((name, why)) => refusal(&name, &why, dashboard),
    };
    v.show(press, &rendered).await
}

async fn put(v: &View<'_>, name: &str, bytes: Option<Vec<u8>>) -> Result<(), (String, String)> {
    let refused = |error| (name.to_owned(), crate::ui::render::error(v.tr, &error).text());
    let chat = Some(v.chat);
    v.ctx.core.put_bot_file(&v.actor, chat, name, bytes.as_deref()).await.map_err(refused)?;
    if name == "accounts.zip" {
        let on = Some(OptionValue::Bool(bytes.is_some()));
        v.ctx.core.set_bot_setting(&v.actor, chat, "USE_SERVICE_ACCOUNTS", on).await.map_err(refused)?;
    }
    Ok(())
}
