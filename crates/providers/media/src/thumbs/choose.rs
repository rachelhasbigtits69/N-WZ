//! Chooses how each leeched file goes to Telegram and with which thumbnail. `plan`: the kind and thumbnail sources in
//! order, first success wins, none with `-t none`; `leech_thumb`, `media`: try them; `user`: the `-t` or stored
//! thumbnail; `existing`: accepts a file within limits.

use std::path::{Component, Path, PathBuf};

use rmlx_types::{
    FileEntry, FileScope, LeechKind, LeechMedia, MediaInfo, OptionValue, StoredFile, TaskCtx, TaskError, ThumbRequest,
    thumbnail_layout,
};

use super::{Thumbs, cover, fetch, frame, grid, limit, relative, tmdb};

const NO_THUMB_SIZE: (u32, u32) = (480, 320);

#[derive(Debug, Clone, PartialEq, Eq)]
enum User {
    Off,
    Unset,
    Set(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    User,
    YtDlp,
    Beside,
    Cover,
    Poster,
    Grid(u32, u32),
    Frame,
}

#[derive(Debug, Clone, Copy, Default)]
struct Facts {
    video: bool,
    audio: bool,
    image: bool,
    as_doc: bool,
    user_set: bool,
    user_off: bool,
    auto_thumbnail: bool,
    layout: Option<(u32, u32)>,
}

fn plan(facts: Facts) -> (LeechKind, Vec<Source>) {
    let mut sources = Vec::new();
    if facts.user_set {
        sources.push(Source::User);
    }
    if !facts.image {
        sources.extend([Source::YtDlp, Source::Beside]);
        if facts.audio && !facts.video {
            sources.push(Source::Cover);
        }
        if facts.auto_thumbnail {
            sources.push(Source::Poster);
        }
    }
    let kind = if facts.as_doc || !(facts.video || facts.audio || facts.image) {
        if facts.video {
            sources.push(Source::Frame);
        }
        LeechKind::Document
    } else if facts.video {
        if let Some((cols, rows)) = facts.layout {
            sources.push(Source::Grid(cols, rows));
        }
        sources.push(Source::Frame);
        LeechKind::Video
    } else if facts.audio {
        LeechKind::Audio
    } else {
        LeechKind::Photo
    };
    if facts.user_off {
        sources.clear();
    }
    (kind, sources)
}

pub(super) async fn leech_thumb(
    thumbs: &Thumbs,
    entry: &FileEntry,
    request: &ThumbRequest,
    ctx: &TaskCtx,
) -> Result<LeechMedia, TaskError> {
    let path = entry.part.as_ref().map_or(&entry.path, |part| &part.source);
    let file = ctx.folder.join(path);
    let info = thumbs.prober.probe(&file).await.unwrap_or_default();
    let user = user(thumbs, request, ctx).await?;
    let auto = matches!(ctx.settings.get("AUTO_THUMBNAIL"), Some(OptionValue::Bool(true)));
    let facts = Facts {
        video: info.is_video(),
        audio: info.is_audio(),
        image: info.image,
        as_doc: request.as_doc || entry.part.is_some(),
        user_set: matches!(user, User::Set(_)),
        user_off: user == User::Off,
        auto_thumbnail: auto,
        layout: request.layout.as_deref().and_then(thumbnail_layout),
    };
    let (kind, sources) = plan(facts);
    let name = entry.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut thumbnail = None;
    for source in sources {
        let found = match source {
            Source::User => match &user {
                User::Set(path) => Ok(path.clone()),
                _ => continue,
            },
            Source::YtDlp | Source::Beside => {
                let stem = Path::new(&name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let dir = if source == Source::YtDlp { ctx.folder.join("yt-dlp-thumb") } else { ctx.folder.clone() };
                existing(thumbs, dir.join(format!("{stem}.jpg"))).await
            }
            Source::Cover => cover::cover(thumbs, &file, ctx).await,
            Source::Poster => tmdb::poster(thumbs, &name, facts.as_doc, ctx).await,
            Source::Grid(cols, rows) => grid::grid(thumbs, &file, cols, rows, ctx).await,
            Source::Frame => frame::mid_frame(thumbs, &file, info.duration, ctx).await,
        };
        match found {
            Ok(path) => {
                thumbnail = Some(path);
                break;
            }
            Err(TaskError::Cancelled) => return Err(TaskError::Cancelled),
            Err(e) => tracing::debug!(?source, %e, "no thumbnail from this source"),
        }
    }
    Ok(media(thumbs, kind, &info, thumbnail, ctx).await)
}

async fn media(
    thumbs: &Thumbs,
    kind: LeechKind,
    info: &MediaInfo,
    thumbnail: Option<PathBuf>,
    ctx: &TaskCtx,
) -> LeechMedia {
    let mut media = LeechMedia {
        kind,
        duration: None,
        width: None,
        height: None,
        performer: None,
        title: None,
        thumbnail: thumbnail.clone().map(|t| relative(ctx, t)),
    };
    match kind {
        LeechKind::Video => {
            media.duration = info.duration;
            let size = match &thumbnail {
                Some(t) => thumbs.prober.probe(t).await.ok().and_then(|i| i.width.zip(i.height)),
                None => None,
            };
            let (width, height) = size.unwrap_or(NO_THUMB_SIZE);
            (media.width, media.height) = (Some(width), Some(height));
        }
        LeechKind::Audio => {
            media.duration = info.duration;
            (media.performer, media.title) = (info.artist.clone(), info.title.clone());
        }
        LeechKind::Document | LeechKind::Photo => {}
    }
    media
}

async fn user(thumbs: &Thumbs, request: &ThumbRequest, ctx: &TaskCtx) -> Result<User, TaskError> {
    match request.user.as_deref() {
        Some("none") => return Ok(User::Off),
        Some(link) if link.starts_with("http://") || link.starts_with("https://") => {
            match fetch::image(thumbs, link, ctx).await {
                Ok(path) => return Ok(User::Set(path)),
                Err(TaskError::Cancelled) => return Err(TaskError::Cancelled),
                Err(e) => tracing::warn!(%e, "the -t link gave no thumbnail"),
            }
        }
        Some(path) if Path::new(path).components().all(|c| matches!(c, Component::Normal(_))) => {
            match existing(thumbs, ctx.folder.join(path)).await {
                Ok(path) => return Ok(User::Set(path)),
                Err(e) => tracing::warn!(%e, "the user thumbnail can't be used"),
            }
        }
        Some(path) => tracing::warn!(path, "the user thumbnail isn't inside the task folder"),
        None => {}
    }
    match ctx.files.copy_in(StoredFile::Thumbnail, FileScope::Own).await {
        Ok(Some(path)) => Ok(existing(thumbs, ctx.folder.join(path)).await.map_or(User::Unset, User::Set)),
        Ok(None) => Ok(User::Unset),
        Err(e) => {
            tracing::warn!(%e, "the stored thumbnail can't be copied in");
            Ok(User::Unset)
        }
    }
}

async fn existing(thumbs: &Thumbs, path: PathBuf) -> Result<PathBuf, TaskError> {
    let meta = tokio::fs::symlink_metadata(&path).await.map_err(|e| super::failed(&e))?;
    if !meta.is_file() {
        return Err(super::failed(&"not a regular file"));
    }
    limit::check(thumbs.prober.as_ref(), &path).await?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use rmlx_types::LeechKind;

    use super::{Facts, Source, plan};

    const VIDEO: Facts = Facts {
        video: true,
        audio: true,
        image: false,
        as_doc: false,
        user_set: false,
        user_off: false,
        auto_thumbnail: false,
        layout: None,
    };

    #[test]
    fn sources_follow_wzmlx_order() {
        use Source::*;
        let cases = [
            (
                Facts { user_set: true, auto_thumbnail: true, ..VIDEO },
                LeechKind::Video,
                vec![User, YtDlp, Beside, Poster, Frame],
            ),
            (Facts { layout: Some((2, 3)), ..VIDEO }, LeechKind::Video, vec![YtDlp, Beside, Grid(2, 3), Frame]),
            (Facts { user_off: true, auto_thumbnail: true, ..VIDEO }, LeechKind::Video, vec![]),
            (Facts { user_off: true, auto_thumbnail: true, as_doc: true, ..VIDEO }, LeechKind::Document, vec![]),
            (Facts { user_off: true, auto_thumbnail: true, video: false, ..VIDEO }, LeechKind::Audio, vec![]),
            (Facts { as_doc: true, layout: Some((2, 2)), ..VIDEO }, LeechKind::Document, vec![YtDlp, Beside, Frame]),
            (
                Facts { video: false, auto_thumbnail: true, ..VIDEO },
                LeechKind::Audio,
                vec![YtDlp, Beside, Cover, Poster],
            ),
            (Facts { video: false, audio: false, image: true, user_set: true, ..VIDEO }, LeechKind::Photo, vec![User]),
            (Facts { video: false, audio: false, ..VIDEO }, LeechKind::Document, vec![YtDlp, Beside]),
        ];
        for (facts, kind, sources) in cases {
            assert_eq!(plan(facts), (kind, sources), "{facts:?}");
        }
    }
}
