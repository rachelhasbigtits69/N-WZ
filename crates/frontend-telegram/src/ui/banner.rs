//! `USE_IMAGES` banners: a random image with the text as caption, falling back to plain text. `on`, `limit`, `pick`:
//! whether and which; `send`, `post`, `edit`: deliver and update, an edit cut to what a caption holds; `photo`,
//! `send_photo`: the photo path.

use rmlx_engine::images::search::images;
use rmlx_types::{ChatRef, OptionValue, Settings};

use crate::client::transport::{MessageRef, TransportError};
use crate::dispatch::handler::Ctx;
use crate::ui::render::{Photo, Rendered};

const CAPTION: usize = 1024;

#[must_use]
pub fn on(ctx: &Ctx) -> bool {
    ctx.config.get("USE_IMAGES") == Some(OptionValue::Bool(true)) && !images(&*ctx.config).is_empty()
}

#[must_use]
pub fn limit(limit: usize, banner: bool) -> usize {
    if banner { limit.min(2) } else { limit }
}

fn pick(ctx: &Ctx, rendered: &Rendered) -> Option<Photo> {
    if ctx.config.get("USE_IMAGES") != Some(OptionValue::Bool(true)) || rendered.text().encode_utf16().count() > CAPTION
    {
        return None;
    }
    let all = images(&*ctx.config);
    let n = u64::try_from(all.len()).ok().filter(|n| *n > 0)?;
    let i = usize::try_from(getrandom::u64().ok()? % n).ok()?;
    Some(photo(&all[i]))
}

pub async fn send(
    ctx: &Ctx,
    to: ChatRef,
    reply_to: Option<i64>,
    rendered: &Rendered,
) -> Result<MessageRef, TransportError> {
    post(ctx, to, reply_to, rendered).await.map(|(at, _)| at)
}

pub async fn post(
    ctx: &Ctx,
    to: ChatRef,
    reply_to: Option<i64>,
    rendered: &Rendered,
) -> Result<(MessageRef, bool), TransportError> {
    match pick(ctx, rendered) {
        Some(photo) => send_photo(ctx, to, reply_to, rendered, photo).await,
        None => ctx.transport.send(to, reply_to, rendered).await.map(|at| (at, false)),
    }
}

pub async fn edit(ctx: &Ctx, at: MessageRef, rendered: &Rendered, photo: bool) -> Result<(), TransportError> {
    if photo && rendered.text().encode_utf16().count() > CAPTION {
        let cut = rendered.fitting(CAPTION).iter().cloned().fold(Rendered::new(), Rendered::piece);
        return ctx.transport.edit(at, &rendered.keyboard().iter().cloned().fold(cut, Rendered::row)).await;
    }
    if photo && let Some(image) = pick(ctx, rendered) {
        match ctx.transport.edit_photo(at, &rendered.clone().photo(image)).await {
            Err(TransportError::BadPhoto | TransportError::Gone | TransportError::Failed(_)) => {}
            done => return done,
        }
    }
    ctx.transport.edit(at, rendered).await
}

#[must_use]
pub fn photo(image: &str) -> Photo {
    if image.starts_with("http") { Photo::Url(image.into()) } else { Photo::Id(image.into()) }
}

pub async fn send_photo(
    ctx: &Ctx,
    to: ChatRef,
    reply_to: Option<i64>,
    rendered: &Rendered,
    photo: Photo,
) -> Result<(MessageRef, bool), TransportError> {
    match ctx.transport.send(to, reply_to, &rendered.clone().photo(photo)).await {
        Err(TransportError::BadPhoto | TransportError::Gone | TransportError::Failed(_)) => {
            ctx.transport.send(to, reply_to, rendered).await.map(|at| (at, false))
        }
        sent => sent.map(|at| (at, true)),
    }
}

#[cfg(test)]
mod tests {
    use rmlx_types::ChatRef;

    use super::{edit, send};
    use crate::client::transport::Sent;
    use crate::testing::Harness;
    use crate::ui::render::{Button, Media, Photo, Rendered};

    #[tokio::test]
    async fn a_banner_carries_the_text_and_a_refused_one_still_delivers_it() {
        let h = Harness::new(
            "USE_IMAGES = true
IMAGES = [\"https://a.example/1.jpg\"]",
        )
        .await;
        let to = ChatRef { chat: -100, thread: None };
        let text = Rendered::new().bold("Bot Statistics");
        let banner_at = send(&h.ctx, to, Some(5), &text).await.unwrap();
        h.fake.refuse_photos();
        send(&h.ctx, to, Some(5), &text).await.unwrap();
        let [Sent::Send { rendered: banner, .. }, Sent::Send { rendered: plain, .. }] = &h.fake.take()[..] else {
            panic!()
        };
        assert_eq!(banner.media(), Some(&Media::Photo(Photo::Url("https://a.example/1.jpg".into()))));
        assert_eq!((plain.media(), plain.text()), (None, "Bot Statistics".into()));
        edit(&h.ctx, banner_at, &Rendered::from("Bot Statistics 2"), true).await.unwrap();
        let [Sent::Edit { rendered, .. }] = &h.fake.take()[..] else { panic!("a refused swap edits the caption") };
        assert_eq!(rendered.text(), "Bot Statistics 2");

        let long = Rendered::from("x".repeat(2000)).row([Button::url("Open", "https://a.example")]);
        edit(&h.ctx, banner_at, &long, true).await.unwrap();
        let [Sent::Edit { rendered, .. }] = &h.fake.take()[..] else { panic!("a long page is cut, not refused") };
        assert_eq!((rendered.text().encode_utf16().count(), rendered.keyboard()), (1024, long.keyboard()));
    }
}
