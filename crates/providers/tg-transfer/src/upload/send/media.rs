//! How each file goes to Telegram: kind, attributes and thumbnail, else a plain document. `request`: the task's
//! thumbnail choice; `linked`: thumbnail from a `-t` message link; `reads`: whose chats that link may name; `tg_link`:
//! parses `t.me` links; `media`: per file, falling back to a document if no thumbnail can be made.

use rmlx_types::{
    BotReads, Destination, FileEntry, LeechKind, LeechMedia, OptionValue, Role, TaskCtx, TaskError, ThumbRequest,
    UploadJob,
};
use tracing::warn;
use vaegram::types::PeerRef;

use super::{Sender, retry};

const LINKED: &str = "thumb-link.jpg";
const LINKED_MAX: u64 = 20 << 20;

pub(crate) async fn request(job: &UploadJob, sender: &dyn Sender, ctx: &TaskCtx) -> ThumbRequest {
    let layout = job.opts.thumbnail_layout.clone().or_else(|| match ctx.settings.get("THUMBNAIL_LAYOUT") {
        Some(OptionValue::Str(layout)) if !layout.is_empty() => Some(layout),
        _ => None,
    });
    let user = match job.opts.thumbnail.as_deref() {
        Some(link) if tg_link(link).is_some() => linked(link, job, sender, ctx).await,
        thumb => thumb.map(str::to_owned),
    };
    ThumbRequest { user, layout, as_doc: ctx.leech.is_some_and(|l| l.as_doc) }
}

async fn linked(link: &str, job: &UploadJob, sender: &dyn Sender, ctx: &TaskCtx) -> Option<String> {
    let (chat, id) = tg_link(link)?;
    let from = (chat.clone(), reads(job, &chat));
    let to = ctx.folder.join(LINKED);
    match retry(|| sender.save_image(from.clone(), id, LINKED_MAX, &to)).await {
        Ok(true) => Some(LINKED.to_owned()),
        Ok(false) => None,
        Err(e) => {
            warn!(%e, "the -t message can't be read");
            None
        }
    }
}

fn reads(job: &UploadJob, chat: &PeerRef) -> BotReads {
    let here = job.origin.telegram().is_some_and(|(from, _)| *chat == PeerRef::Id(from.chat));
    match job.dest {
        _ if job.role >= Role::Sudo || here => BotReads::Any,
        Destination::Telegram { pm: Some(who), .. } => BotReads::Member(who),
        _ => BotReads::Public,
    }
}

fn tg_link(link: &str) -> Option<(PeerRef, i32)> {
    let hosts = ["https://t.me/", "https://telegram.me/", "https://telegram.dog/", "https://telegram.space/"];
    let path = hosts.iter().find_map(|host| link.strip_prefix(host))?;
    let parts: Vec<&str> = path.split(['?', '#']).next()?.split('/').filter(|p| !p.is_empty()).collect();
    let id = parts.last()?.parse().ok()?;
    match parts[..] {
        ["c", chat, .., _] if parts.len() <= 4 => Some((PeerRef::Id(format!("-100{chat}").parse().ok()?), id)),
        [name, _] | [name, _, _] if name != "c" => Some((PeerRef::Username(name.into()), id)),
        _ => None,
    }
}

pub(crate) async fn media(entry: &FileEntry, request: &ThumbRequest, ctx: &TaskCtx) -> Result<LeechMedia, TaskError> {
    let document = LeechMedia {
        kind: LeechKind::Document,
        duration: None,
        width: None,
        height: None,
        performer: None,
        title: None,
        thumbnail: None,
    };
    let Some(media) = &ctx.media else { return Ok(document) };
    match media.leech_thumb(entry, request, ctx).await {
        Err(TaskError::Cancelled) => Err(TaskError::Cancelled),
        Err(e) => {
            warn!(%e, "no media facts; sending as a document");
            Ok(document)
        }
        found => found,
    }
}

#[cfg(test)]
mod tests {
    use vaegram::types::PeerRef;

    use rmlx_types::{BotReads, ChatRef, Destination, FileSet, Origin, Role, UploadJob};

    use super::{reads, tg_link};

    #[test]
    fn a_thumbnail_link_reads_only_what_the_tasks_owner_may() {
        let job = |role, pm| UploadJob {
            role,
            origin: Origin::Telegram { chat: ChatRef { chat: -5, thread: None }, message: 3 },
            ..UploadJob::owner(FileSet::default(), Destination::Telegram { chat: None, copy: None, pm })
        };
        assert_eq!(reads(&job(Role::User, Some(7)), &PeerRef::Id(-6)), BotReads::Member(7));
        assert_eq!(reads(&job(Role::User, None), &PeerRef::Id(-6)), BotReads::Public);
        assert_eq!(reads(&job(Role::User, Some(7)), &PeerRef::Id(-5)), BotReads::Any, "the task's own chat");
        assert_eq!(reads(&job(Role::Sudo, None), &PeerRef::Id(-6)), BotReads::Any);
    }

    #[test]
    fn thumbnail_links_name_a_message() {
        assert_eq!(tg_link("https://t.me/c/123/4/56"), Some((PeerRef::Id(-100_123), 56)));
        assert_eq!(tg_link("https://t.me/rmlx/7"), Some((PeerRef::Username("rmlx".into()), 7)));
        assert_eq!(tg_link("https://t.me/rmlx/2/7?single"), Some((PeerRef::Username("rmlx".into()), 7)));
        assert_eq!(tg_link("https://example.com/a.jpg"), None);
    }
}
