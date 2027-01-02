//! The browser's `/tasks` downloads page. `list`: tasks; `add`, `add_file`, `start`: submit links or uploaded files;
//! `is_video`: sends video site links to yt-dlp; `cancel`, `cancel_all`, `force`: control; `prompts`, `answer`:
//! pending questions; `select`: the file selector's address.

use std::collections::BTreeMap;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Query, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Form, Router};
use rmlx_engine::args;
use rmlx_engine::args::task::BadFlag;
use rmlx_engine::core::CoreError;
use rmlx_engine::core::tasks::TaskInfo;
use rmlx_types::{
    Answer as Reply, ChatRef, Destination, EngineHint, OptionValue, Prompt, PromptId, Source, TaskId, TaskSpec,
    TgTarget,
};
use serde::Deserialize;
use serde_json::json;

use super::panel::{Answer, Proven, done, failed, role, said, say, see, sent};
use crate::auth::Viewer;
use crate::state::Web;

pub const SAVE: &str = "saved";

pub fn routes() -> Router<Web> {
    Router::new()
        .route("/tasks", get(page).post(add))
        .route("/tasks/file", post(add_file).layer(DefaultBodyLimit::max(16 * 1024 * 1024)))
        .route("/tasks/list", get(list))
        .route("/tasks/cancel", post(cancel))
        .route("/tasks/cancel/all", post(cancel_all))
        .route("/tasks/force", post(force))
        .route("/tasks/prompts", get(prompts))
        .route("/tasks/answer", post(answer))
        .route("/tasks/select", post(select))
}

async fn page(State(web): State<Web>, headers: HeaderMap, viewer: Result<Viewer, StatusCode>) -> Response {
    let built = web.host.sampler.as_ref().is_none_or(|sampler| !sampler.missing().contains_key("MEGA"));
    let mega = built && web.core.setting("DISABLE_MEGA") != Some(OptionValue::Bool(true));
    see(viewer, &headers, json!({ "mega": mega }))
}

#[derive(Deserialize)]
struct Which {
    #[serde(default)]
    all: bool,
}

async fn list(State(web): State<Web>, viewer: Viewer, Query(which): Query<Which>) -> Answer {
    let tasks = web.core.list(&viewer.actor, None, which.all).await.map_err(failed)?;
    Ok(sent(tasks.iter().map(TaskInfo::json).collect::<Vec<_>>()))
}

#[derive(Deserialize)]
struct How {
    #[serde(default)]
    flags: String,
    to: String,
    #[serde(default)]
    engine: String,
}

#[derive(Deserialize)]
struct Add {
    link: String,
    #[serde(flatten)]
    how: How,
}

async fn add(State(web): State<Web>, caller: Proven, Form(form): Form<Add>) -> Answer {
    let Some(source) = args::link::classify(form.link.trim()) else {
        return Err(said(StatusCode::BAD_REQUEST, "That isn't a link RMLX can download."));
    };
    start(&web, caller, source, form.how).await
}

#[derive(Deserialize)]
struct Upload {
    name: String,
    #[serde(flatten)]
    how: How,
}

async fn add_file(State(web): State<Web>, caller: Proven, Query(file): Query<Upload>, bytes: Bytes) -> Answer {
    if bytes.is_empty() {
        return Err(said(StatusCode::BAD_REQUEST, "That file is empty."));
    }
    let name = file.name.to_ascii_lowercase();
    let source = match name.rsplit_once('.').map(|(_, ext)| ext) {
        Some("torrent") => Source::TorrentFile(bytes.into()),
        Some("nzb") => Source::NzbFile(bytes.into()),
        Some("dlc") => Source::DlcFile(bytes.into()),
        _ => return Err(said(StatusCode::BAD_REQUEST, "Choose a .torrent, .nzb or .dlc file.")),
    };
    start(&web, caller, source, file.how).await
}

const VIDEO: &[&str] = &[
    "youtube.com",
    "youtu.be",
    "vimeo.com",
    "dailymotion.com",
    "twitch.tv",
    "tiktok.com",
    "instagram.com",
    "facebook.com",
    "fb.watch",
    "twitter.com",
    "x.com",
    "reddit.com",
    "soundcloud.com",
    "bilibili.com",
];

fn is_video(source: &Source) -> bool {
    let Source::Url(link) = source else { return false };
    let Some(host) = link.expose().parse::<Uri>().ok().and_then(|url| url.host().map(str::to_ascii_lowercase)) else {
        return false;
    };
    VIDEO.iter().any(|site| host.strip_suffix(site).is_some_and(|rest| rest.is_empty() || rest.ends_with('.')))
}

async fn start(web: &Web, caller: Proven, source: Source, how: How) -> Answer {
    let bad = |text: &str| Err(said(StatusCode::BAD_REQUEST, text));
    let leech = how.to == "telegram";
    let from_telegram = matches!(source, Source::TgMessage { .. } | Source::TgPublic { .. });
    if (leech || from_telegram) && !web.host.telegram {
        return bad("Telegram isn't connected. Set BOT_TOKEN, TELEGRAM_API and TELEGRAM_HASH, then restart.");
    }
    let mapped = match args::parse(&how.flags).task(leech) {
        Ok(mapped) => mapped,
        Err(BadFlag { flag }) => return Err(said(StatusCode::BAD_REQUEST, &say(BadFlag::KEY, &[("flag", flag)]))),
    };
    if mapped.opts.bulk.is_some() || mapped.opts.multi > 1 {
        return bad("Paste one link a line instead of using -b or -i.");
    }
    let mut engine = match how.engine.as_str() {
        "" if mapped.engine == EngineHint::Auto
            && is_video(&source)
            && web.core.setting("DISABLE_YTDLP") != Some(OptionValue::Bool(true)) =>
        {
            EngineHint::Named("ytdlp".into())
        }
        "" => mapped.engine,
        name @ ("ytdlp" | "qbittorrent" | "jdownloader" | "sabnzbd") => EngineHint::Named(name.into()),
        _ => return bad("No such download tool."),
    };
    let dest = match (how.to.as_str(), mapped.dest) {
        ("pc", _) => Destination::Ext { provider: SAVE.into(), params: BTreeMap::new() },
        ("mega", _) => Destination::Mega,
        ("hosts", _) => Destination::Hosts(Vec::new()),
        ("telegram", Destination::Telegram { chat, copy, .. }) => {
            let me = web.core.telegram_id(caller.actor.user).await.map_err(failed)?;
            let logs = matches!(web.core.setting("LEECH_LOG_CHAT"), Some(OptionValue::Str(c)) if !c.trim().is_empty());
            let own = me.filter(|_| !logs).map(|chat| TgTarget::Chat(ChatRef { chat, thread: None }));
            Destination::Telegram { chat: chat.or(own), copy, pm: me }
        }
        ("cloud" | "copy", dest) => {
            let category = mapped.opts.category.as_deref();
            web.core.mirror_dest(caller.actor.user, dest, false, category).await.map_err(failed)?
        }
        _ => return bad("Choose where to send it."),
    };
    let dest = if how.to == "copy" {
        engine = EngineHint::Clone;
        match source {
            Source::MegaLink(_) => Destination::Mega,
            Source::GDriveId(_) | Source::RclonePath(_) => dest,
            _ => return bad("Only a Drive, rclone or MEGA link can be copied inside the cloud."),
        }
    } else {
        dest
    };
    if mapped.opts.category.is_some() && !leech && !matches!(dest, Destination::GDrive { .. } | Destination::YouTube) {
        return bad(&say("gate.category_needs_cloud", &[]));
    }
    let spec = TaskSpec { owner: caller.actor.user, origin: caller.origin, source, engine, opts: mapped.opts, dest };
    let ytdlp = spec.engine == EngineHint::Named("ytdlp".into());
    let id = match web.core.submit(&caller.actor, None, spec).await {
        Err(CoreError::Registry(_)) if ytdlp => {
            return bad("This link needs yt-dlp and FFmpeg. Install both, then restart RMLX.");
        }
        id => id.map_err(failed)?,
    };
    let mut answer = sent(json!({ "id": id.0 }));
    *answer.status_mut() = StatusCode::CREATED;
    Ok(answer)
}

#[derive(Deserialize)]
struct One {
    id: u64,
}

async fn cancel(State(web): State<Web>, caller: Proven, Form(form): Form<One>) -> Answer {
    match web.core.cancel(&caller.actor, None, TaskId(form.id)).await {
        Ok(()) | Err(CoreError::NoTask) => Ok(done()),
        Err(error) => Err(failed(error)),
    }
}

async fn cancel_all(State(web): State<Web>, caller: Proven) -> Answer {
    let cancelled = web.core.cancel_all(&caller.actor, None).await.map_err(failed)?;
    Ok(sent(json!({ "cancelled": cancelled })))
}

async fn force(State(web): State<Web>, caller: Proven, Form(form): Form<One>) -> Answer {
    web.core.force_start(&caller.actor, None, TaskId(form.id), None).await.map_err(failed)?;
    Ok(done())
}

async fn prompts(State(web): State<Web>, viewer: Viewer) -> Answer {
    role(&web, &viewer.actor).await?;
    let open = web.core.choices(&viewer.actor, None).await.map_err(failed)?;
    let shown: Vec<_> = open
        .into_iter()
        .map(|(id, task, prompt)| match prompt {
            Prompt::Choose { key, args, options, .. } => {
                let mut args: Vec<_> = args.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
                args.push(("timeout", ""));
                json!({ "id": id.0, "task": task.0, "text": say(&key, &args), "options": options })
            }
            _ => json!({ "id": id.0, "task": task.0, "text": "Choose which files to download." }),
        })
        .collect();
    Ok(sent(shown))
}

#[derive(Deserialize)]
struct Chosen {
    id: u64,
    option: usize,
}

async fn answer(State(web): State<Web>, caller: Proven, Form(form): Form<Chosen>) -> Answer {
    web.core.answer(&caller.actor, None, PromptId(form.id), Reply::Chosen(form.option)).await.map_err(failed)?;
    Ok(done())
}

async fn select(State(web): State<Web>, caller: Proven, Form(form): Form<One>) -> Answer {
    let key = web.core.prompt_link(&caller.actor, None, PromptId(form.id)).await.map_err(failed)?;
    Ok(sent(json!({ "url": format!("/app/files?prompt={}&key={key}", form.id) })))
}

#[cfg(test)]
mod tests {
    use rmlx_types::Secret;

    use super::*;

    #[test]
    fn only_a_video_sites_own_link_goes_to_ytdlp() {
        let video = |link: &str| is_video(&Source::Url(Secret::new(link)));
        assert!(video("https://www.YouTube.com/watch?v=1") && video("https://youtu.be/1"));
        assert!(
            !video("https://notyoutube.com/a.mp4")
                && !video("https://x.com.example/a")
                && !video("https://a.test/youtube.com")
        );
    }
}
