//! Export and Import of a user's settings as a passphrase-sealed file. `press`: asks for the passphrase or file;
//! `export`: sends the sealed file; `import`: downloads the file, deletes the user's message and restores it, size
//! checked before download.

use tracing::warn;

use super::{View, edit, page};
use crate::client::transport::Message;
use crate::dispatch::handler::{Ctx, HandlerError, Press};
use crate::dispatch::router::uset_chat;
use crate::ui::input::{self, Input, Wanted};
use crate::ui::render::{self, Rendered};

const LIMIT: u64 = 512 * 1024;

pub(super) async fn press(ctx: &Ctx, press: &Press) -> Result<(), HandlerError> {
    let chat = uset_chat(ctx, &press.actor, press.callback.message.chat).await;
    let v = View { ctx, tr: &press.tr, actor: press.actor, chat, user: press.callback.from.clone() };
    v.answer(press, "", false).await?;
    let export = press.data.action() == "export";
    let t = |key: &str| v.tr.get(&format!("tg_portal.{}.{key}", press.data.action()), &[]);
    let page = Rendered::title(t("title")).note(t("about")).plain("\n\n").plain(t("ask"));
    let page = v.foot(page, "page", "main");
    v.show(press, &edit::waiting(&v, &page)).await?;
    let wanted = if export { Wanted::Text } else { Wanted::Document };
    match input::wait(ctx, press, wanted, &page).await {
        Input::Got(message) => {
            let note = if export { self::export(&v, &message.text).await } else { import(&v, &message).await };
            ctx.transport.send(press.callback.message.chat, None, &note).await?;
        }
        Input::TimedOut => {}
        Input::Ended => return Ok(()),
    }
    v.show(press, &page::render(&v, &v.values().await?, "main")).await
}

async fn export(v: &View<'_>, passphrase: &str) -> Rendered {
    match v.ctx.core.export_settings(&v.actor, Some(v.chat), passphrase).await {
        Ok((file, count)) => Rendered::title(v.tr.get("tg_portal.exported", &[]))
            .note(v.tr.get("tg_portal.count", &[("count", &count.to_string())]))
            .document(format!("rmlx-settings-{}.json", v.user.id), file),
        Err(e) => render::error(v.tr, &e),
    }
}

async fn import(v: &View<'_>, message: &Message) -> Rendered {
    let failed = |why: Rendered| Rendered::title(v.tr.get("tg_portal.import_failed", &[])).note(why);
    let passphrase = message.caption.as_deref().map(str::trim).unwrap_or_default();
    let size = message.document.as_ref().map_or(0, |d| d.size);
    let file = if passphrase.is_empty() {
        Err(v.tr.get("tg_portal.no_caption", &[]))
    } else if size > LIMIT {
        Err(v.tr.get("tg_portal.too_big", &[]))
    } else {
        let file = v.ctx.transport.download(message.at, LIMIT).await;
        file.map_err(|e| v.ta("bad.download", &[("why", &render::untold(v.tr, &e))]))
    };
    if let Err(error) = v.ctx.transport.delete(message.at).await {
        warn!(%error, "the settings file wasn't deleted");
    }
    let file = match file {
        Ok(file) => file,
        Err(why) => return failed(why.into()),
    };
    match v.ctx.core.import_settings(&v.actor, Some(v.chat), &file, passphrase).await {
        Ok((taken, ignored)) => {
            let ignored = (!ignored.is_empty()).then(|| Rendered::new().code(ignored.join(", ")));
            Rendered::title(v.tr.get("tg_portal.restored", &[]))
                .note(v.tr.get("tg_portal.restored_count", &[("count", &taken.to_string())]))
                .fields(ignored.map(|keys| (v.tr.get("tg_portal.ignored", &[]), keys)))
        }
        Err(e) => failed(render::error(v.tr, &e)),
    }
}

#[cfg(test)]
mod tests {
    use rmlx_types::OptionValue;

    use super::{export, import};
    use crate::client::transport::{Document, Message, MessageRef, Sent};
    use crate::commands::settings::user::View;
    use crate::testing::{CHAT, Harness, OWNER, user};
    use crate::ui::render::Media;

    const OTHER: i64 = 102;

    #[tokio::test]
    async fn an_export_imports_into_another_user_and_the_file_is_deleted() {
        let h = Harness::new(&format!("SUDO_USERS = [{OTHER}]")).await;
        let view = async |id| {
            let actor = h.actor(id).await;
            (actor, h.ctx.tr(actor.user).await)
        };
        let ((me, my_tr), (them, their_tr)) = (view(OWNER).await, view(OTHER).await);
        h.ctx.core.set_user_setting(&me, None, "LEECH_PREFIX", Some(OptionValue::Str("@me".into()))).await.unwrap();
        let mine = View { ctx: &h.ctx, tr: &my_tr, actor: me, chat: CHAT, user: user(OWNER) };
        let sent = export(&mine, "correct horse battery").await;
        let Some(Media::Document { name, data }) = sent.media() else { panic!("{}", sent.text()) };
        assert_eq!(name, &format!("rmlx-settings-{OWNER}.json"));

        let at = MessageRef { chat: CHAT, id: 60 };
        let mut file = Message::new(at, "");
        file.sender = Some(user(OTHER));
        file.caption = Some(" correct horse battery ".into());
        file.document = Some(Document { name: Some(name.clone()), mime: None, size: data.len() as u64, duration: 0 });
        h.fake.add_file(at, data.clone());
        let theirs = View { ctx: &h.ctx, tr: &their_tr, actor: them, chat: CHAT, user: user(OTHER) };
        assert_eq!(import(&theirs, &file).await.text(), "⧉ Your settings are back\nSettings restored: 1");
        assert!(h.fake.take().contains(&Sent::Delete(at)), "the passphrase's message is gone");
        let prefix = h.ctx.core.user_setting(&them, None, "LEECH_PREFIX").await.unwrap();
        assert_eq!(prefix, Some(OptionValue::Str("@me".into())));
    }
}
