//! `/addimage` and `/images`, sudo only through the bot-settings door. `add_image`: a given link or replied photo;
//! `images`, `images_press`: the gallery and its buttons; `gallery`, `open`, `show`: render an image, coping with
//! refused photos; `empty`, `gone`: no image left.

use std::sync::Arc;

use rmlx_engine::images::search::images as stored;
use rmlx_types::{ChatRef, UserId};

use crate::client::transport::{MessageRef, TransportError};
use crate::dispatch::callback::Menu;
use crate::dispatch::handler::{Call, Ctx, Handled, HandlerError, Press};
use crate::settings::suffix;
use crate::ui::banner::{photo, send_photo};
use crate::ui::menu::{MENU_LIFE, button, close, take_menu};
use crate::ui::render::{self, ButtonStyle, Photo, Rendered, Tr};

const MAX_PHOTO: u64 = 5_242_880 * 2;

fn add_command(ctx: &Ctx) -> String {
    format!("addimage{}", suffix(ctx))
}

pub fn add_image(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let tr = &call.tr;
        let editable = ctx.reply(&call.message, &tr.get("tg_images.fetching", &[]).into()).await?;
        let reply = call.message.reply.as_deref();
        let link =
            reply.map(|r| r.text.trim()).filter(|t| !t.is_empty()).or_else(|| call.args.split_whitespace().next());
        let image = match (link, reply.and_then(|r| r.photo.as_ref())) {
            (Some(link), _) if !link.starts_with("https://") => Err("tg_images.not_link"),
            (Some(link), _) => Ok(link.to_owned()),
            (None, Some(photo)) if photo.size > MAX_PHOTO => Err("tg_images.not_photo"),
            (None, Some(photo)) => Ok(photo.id.clone()),
            (None, None) => Err("tg_images.usage"),
        };
        let shown = match image {
            Ok(image) => match ctx.core.add_image(&call.actor, Some(call.message.at.chat), image).await {
                Ok(total) => {
                    let args = [("total", &*total.to_string()), ("cmd", &format!("images{}", suffix(&ctx)))];
                    Rendered::title(tr.get("tg_images.added", &[])).note(tr.get("tg_images.total", &args))
                }
                Err(error) => Rendered::title(tr.get("tg_images.not_added", &[])).note(render::error(tr, &error)),
            },
            Err("tg_images.usage") => {
                let (cmd, page) = (add_command(&ctx), Rendered::title(tr.get("tg_images.title", &[])));
                let args = [("cmd", cmd.as_str())];
                page.note(tr.get("tg_images.usage", &args)).example(tr.get("tg_images.example", &args))
            }
            Err(key) => Rendered::title(tr.get("tg_images.not_added", &[])).note(tr.get(key, &[])),
        };
        ctx.transport.edit(editable, &shown).await?;
        Ok(())
    })
}

pub fn images(ctx: Arc<Ctx>, call: Call) -> Handled {
    Box::pin(async move {
        let (tr, at) = (&call.tr, call.message.at);
        let all = stored(&*ctx.config);
        if all.is_empty() {
            ctx.reply(&call.message, &empty(&ctx, tr)).await?;
            return Ok(());
        }
        let (page, image) = gallery(tr, &all, 0);
        open(&ctx, at.chat, Some(at.id), call.actor.user, &page, image).await
    })
}

pub fn images_press(ctx: Arc<Ctx>, press: Press) -> Handled {
    Box::pin(async move {
        let (tr, at, id) = (&press.tr, press.callback.message, press.callback.id);
        let index: i64 = press.data.args().parse().unwrap_or(0);
        let alert = |key: &str| Rendered::from(tr.get(key, &[]));
        match press.data.action() {
            "turn" => {
                ctx.transport.answer(id, &Rendered::new(), false).await?;
                let all = stored(&*ctx.config);
                let Some(last) = all.len().checked_sub(1) else { return gone(&ctx, at, tr).await };
                let index = usize::try_from(index.rem_euclid(i64::try_from(last + 1).unwrap_or(i64::MAX)));
                show(&ctx, &press, &all, index.unwrap_or(0)).await
            }
            "remov" => {
                let index = usize::try_from(index).unwrap_or(usize::MAX);
                let all = ctx.core.remove_image(&press.actor, Some(at.chat), Some(index)).await?;
                ctx.transport.answer(id, &alert("tg_images.removed"), true).await?;
                match all.len().checked_sub(1) {
                    Some(last) => show(&ctx, &press, &all, index.min(last)).await,
                    None => gone(&ctx, at, tr).await,
                }
            }
            "removall" => {
                ctx.core.remove_image(&press.actor, Some(at.chat), None).await?;
                ctx.transport.answer(id, &alert("tg_images.removed_all"), true).await?;
                gone(&ctx, at, tr).await
            }
            _ => {
                ctx.transport.answer(id, &Rendered::new(), false).await?;
                close(&ctx, &press).await
            }
        }
    })
}

fn empty(ctx: &Ctx, tr: &Tr) -> Rendered {
    let none = tr.get("tg_images.none", &[("cmd", &add_command(ctx))]);
    Rendered::title(tr.get("tg_images.title", &[])).note(none)
}

fn gallery(tr: &Tr, all: &[String], index: usize) -> (Rendered, Photo) {
    let at = i64::try_from(index).unwrap_or_default();
    let key = |text: &str, action: &str, args: &str| button(text.to_owned(), "images", action, args);
    let red = |text: &str, action: &str, args: &str| {
        key(&tr.get(text, &[]), action, args).map(|b| b.styled(ButtonStyle::Danger))
    };
    let mut page = Rendered::title(tr.get("tg_images.title", &[])).note(tr.get("tg_images.about", &[]));
    if all.len() > 1 {
        let turn = |text: &str, to: i64| key(text, "turn", &to.to_string());
        let here = turn(&format!("{}/{}", index + 1, all.len()), at);
        page = page.row([turn("←", at - 1), here, turn("→", at + 1)].into_iter().flatten());
    }
    let remove = [red("tg_images.remove", "remov", &index.to_string()), red("tg_images.remove_all", "removall", "")];
    let page = page.row(remove.into_iter().flatten()).row(key(&tr.get("menu.close", &[]), "close", ""));
    (page, photo(&all[index]))
}

async fn open(
    ctx: &Ctx,
    chat: ChatRef,
    reply_to: Option<i64>,
    owner: UserId,
    page: &Rendered,
    image: Photo,
) -> Result<(), HandlerError> {
    let (at, _) = send_photo(ctx, chat, reply_to, page, image).await?;
    ctx.menus.open(
        at.chat.chat,
        at.id,
        Menu { area: "images", owner: Some(owner), expires: ctx.clock.now() + MENU_LIFE },
    );
    Ok(())
}

async fn show(ctx: &Ctx, press: &Press, all: &[String], index: usize) -> Result<(), HandlerError> {
    let at = press.callback.message;
    let (page, image) = gallery(&press.tr, all, index);
    match ctx.transport.edit_photo(at, &page.clone().photo(image.clone())).await {
        Err(TransportError::BadPhoto) => Ok(ctx.transport.edit(at, &page).await?),
        Err(TransportError::Gone) => {
            let command = take_menu(ctx, at).await?;
            open(ctx, at.chat, command.map(|c| c.id), press.actor.user, &page, image).await
        }
        done => Ok(done?),
    }
}

async fn gone(ctx: &Ctx, at: MessageRef, tr: &Tr) -> Result<(), HandlerError> {
    let command = take_menu(ctx, at).await?;
    ctx.transport.send(at.chat, command.map(|c| c.id), &empty(ctx, tr)).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rmlx_engine::images::search::images as stored;

    use super::{add_image, images, images_press};
    use crate::client::transport::{Message, MessageRef, PhotoFile, Sent};
    use crate::testing::{CHAT, Harness, OWNER, call, press, run, sent, user};
    use crate::ui::render::{Media, Photo};

    #[tokio::test]
    async fn a_refused_image_replaces_the_waiting_message() {
        let h = Harness::new("").await;
        add_image(Arc::clone(&h.ctx), call(&h, 7, "addimage", "https://a.example/1.jpg").await).await.unwrap();
        let [Sent::Send { at, .. }, Sent::Edit { message, rendered }] = &h.fake.take()[..] else { panic!() };
        assert_eq!(at, message);
        assert!(rendered.text().starts_with("⧉ Image not added\n"), "{rendered}");
    }

    #[tokio::test]
    async fn a_link_must_be_https_and_remove_on_the_second_of_three_shows_the_next() {
        let h = Harness::new("").await;
        images(Arc::clone(&h.ctx), call(&h, OWNER, "images", "").await).await.unwrap();
        insta::assert_snapshot!("images_none", sent(&h.fake.take()[0]).1);
        add_image(Arc::clone(&h.ctx), call(&h, OWNER, "addimage", "http://a.example/1.jpg").await).await.unwrap();
        let last = h.fake.take().pop().unwrap();
        assert_eq!(sent(&last).1.text(), "⧉ Image not added\nThe link must start with https://.");
        assert!(stored(&*h.ctx.config).is_empty());

        for link in ["https://a.example/1.jpg", "https://a.example/2.jpg"] {
            add_image(Arc::clone(&h.ctx), call(&h, OWNER, "addimage", link).await).await.unwrap();
        }
        let mut photo = Message::new(MessageRef { chat: CHAT, id: 3 }, "");
        (photo.sender, photo.photo) = (Some(user(OWNER)), Some(PhotoFile { id: "AgACAgUAAx0".into(), size: 90_000 }));
        let mut reply = call(&h, OWNER, "addimage", "").await;
        reply.message.reply = Some(Box::new(photo));
        add_image(Arc::clone(&h.ctx), reply).await.unwrap();
        let last = h.fake.take().pop().unwrap();
        assert_eq!(sent(&last).1.text(), "⧉ Image added\n3 in the list. See them all with /images.");

        images(Arc::clone(&h.ctx), call(&h, OWNER, "images", "").await).await.unwrap();
        let Some(Sent::Send { at, rendered, .. }) = h.fake.take().pop() else { panic!() };
        assert_eq!(rendered.media(), Some(&Media::Photo(Photo::Url("https://a.example/1.jpg".into()))));
        let removing = press(&h, OWNER, at, "images:remov:1").await.unwrap();
        run(&h.ctx, images_press, removing).await;
        let Some(Sent::EditPhoto { rendered, .. }) = h.fake.take().pop() else { panic!() };
        assert_eq!(rendered.keyboard()[0][1].text, "2/2");
        insta::assert_snapshot!("images_gallery", rendered);
        assert_eq!(rendered.media(), Some(&Media::Photo(Photo::Id("AgACAgUAAx0".into()))));
        assert_eq!(stored(&*h.ctx.config), ["https://a.example/1.jpg", "AgACAgUAAx0"]);
        assert!(press(&h, 7, at, "images:turn:0").await.is_err(), "only the opener presses");
    }
}
