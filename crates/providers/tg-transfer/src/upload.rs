//! Upload side of `tg-transfer`: leech to Telegram. `Leech`: implements `Uploader`; `leech`: the upload loop; `items`:
//! natural folder and file order; `Run::send`, `post`: send a file; `buttons`: Save Message and MediaInfo, only on what
//! the main bot sends; `finish`: records in order, regroups, deletes unless seeding; `screenshots`: albums of 10;
//! `remove`: a split original goes after its last part; `inside`: rejects paths outside the folder.

mod caption;
mod copies;
mod group;
mod hyper;
mod limits;
mod send;
mod target;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use futures_util::StreamExt;
use futures_util::stream::FuturesOrdered;
use rmlx_telegram::lease::{Loads, Seat};
use rmlx_telegram::pool::Pool;
use rmlx_tools::Host;
use rmlx_types::{
    Accept, CORRUPTED, ChatRef, Destination, FileEntry, LeechKind, NO_FILES, OptionValue, Provider, SentFile, Settings,
    StepId, StoredLookup, TaskCtx, TaskError, ThumbRequest, Transmission, UploadJob, Uploaded, Uploader, natural,
};
use tracing::warn;

use self::caption::Style;
use self::group::Groups;
use self::send::{Body, Fail, Label, Meter, Outgoing, Sender, Sent, Via, media, retry};

const ENGINE: &str = "VaeGram";
struct Leech {
    sender: Option<Arc<dyn Sender>>,
    settings: Arc<dyn Settings>,
    loads: Loads,
    settled: target::Settled,
}

impl fmt::Debug for Leech {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Leech").field("sender", &self.sender.is_some()).finish_non_exhaustive()
    }
}

pub(crate) fn uploader(host: &Host, telegram: Option<Arc<Pool>>, loads: Loads) -> Arc<dyn Uploader> {
    let sender = telegram.map(|pool| Arc::new(send::Telegram::new(pool)) as Arc<dyn Sender>);
    Arc::new(Leech { sender, settings: Arc::clone(&host.settings), loads, settled: target::Settled::default() })
}

impl Provider for Leech {
    fn id(&self) -> &str {
        "tg-transfer"
    }
}

#[async_trait]
impl Uploader for Leech {
    fn accepts(&self, dest: &Destination) -> Accept {
        if self.sender.is_some() && matches!(dest, Destination::Telegram { .. }) { Accept::Yes(1) } else { Accept::No }
    }

    async fn upload(&self, job: &UploadJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        let Some(sender) = &self.sender else {
            return Err(TaskError::failed("registry.none_accepts", "no Telegram clients"));
        };
        let leech = leech(&**sender, &*self.settings, &self.loads, job, ctx);
        ctx.cancel.run_until_cancelled(leech).await.unwrap_or(Err(TaskError::Cancelled))
    }

    async fn preflight(&self, job: &UploadJob, _: &dyn StoredLookup) -> Result<(), TaskError> {
        match &self.sender {
            Some(sender) => target::preflight(&**sender, job, &*self.settings, &self.settled).await,
            None => Ok(()),
        }
    }

    fn part_limit(&self, job: &UploadJob) -> u64 {
        let session = self.sender.as_ref().and_then(|s| s.session());
        let mode = self.settled.mode(job, &*self.settings, limits::mode(job, &*self.settings));
        limits::part_limit(mode, session)
    }
}

async fn leech(
    sender: &dyn Sender,
    bot: &dyn Settings,
    loads: &Loads,
    job: &UploadJob,
    ctx: &TaskCtx,
) -> Result<Uploaded, TaskError> {
    let target = target::resolve(sender, job, &*ctx.settings).await?;
    let chat = target.chat;
    let seats = if hyper::on(&*ctx.settings) { hyper::seats(sender.seats(), target.mode, chat) } else { Vec::new() };
    let run = Run {
        sender,
        job,
        ctx,
        chat,
        pm: copies::bot_pm(job, ctx, bot),
        origin: job.origin.telegram(),
        mode: target.mode,
        session: sender.session().is_some(),
        loads,
        seats: &seats,
        style: Style::of(&*ctx.settings),
        thumbs: media::request(job, sender, ctx).await,
        buttons: buttons(bot, &*ctx.settings, chat),
        grouping: matches!(ctx.settings.get("MEDIA_GROUP"), Some(OptionValue::Bool(true))),
    };
    let items = items(&job.files.files);
    let mut state = State::default();
    let mut total = 0;
    for item in &items {
        if let Item::File(entry) = item {
            total += entry.size;
            if let Some(part) = &entry.part {
                *state.parts.entry(part.source.clone()).or_default() += 1;
            }
        }
    }
    ctx.progress.set_total(total);
    ctx.progress.update_detail(|d| d.engine = hyper::engine(ENGINE, &seats));
    let parallel = hyper::parallel(&seats);
    let mut flight = FuturesOrdered::new();
    for (at, item) in items.iter().enumerate() {
        match item {
            Item::Shots(shots) => {
                while let Some(done) = flight.next().await {
                    run.finish(&mut state, done).await?;
                }
                run.screenshots(&mut state, shots).await;
            }
            Item::File(entry) => {
                state.total += 1;
                if entry.size == 0 {
                    warn!(file = %entry.path.display(), "a zero-size file is skipped as corrupted");
                    state.corrupted += 1;
                    run.remove(&mut state, entry).await;
                    continue;
                }
                let next = items[at + 1..].iter().find_map(|i| if let Item::File(e) = i { Some(*e) } else { None });
                flight.push_back(run.send(entry, next, state.reply(chat, run.origin)));
                if flight.len() >= parallel
                    && let Some(done) = flight.next().await
                {
                    run.finish(&mut state, done).await?;
                }
            }
        }
    }
    while let Some(done) = flight.next().await {
        run.finish(&mut state, done).await?;
    }
    for group in state.groups.ready() {
        run.regroup(&mut state, group).await;
    }
    if state.total == 0 {
        return Err(TaskError::failed(NO_FILES, "nothing to upload"));
    }
    if state.total <= state.corrupted {
        return Err(refused(CORRUPTED, &state.error));
    }
    let mut uploaded =
        Uploaded { files: state.files, file_count: state.total, corrupted: state.corrupted, ..Uploaded::default() };
    copies::finish(sender, job, ctx, bot, chat, &state.posted, &mut uploaded).await;
    Ok(uploaded)
}

fn buttons(bot: &dyn Settings, user: &dyn Settings, chat: ChatRef) -> Vec<Label> {
    let on = |settings: &dyn Settings, key| matches!(settings.get(key), Some(OptionValue::Bool(true)));
    let info = on(bot, "SHOW_MEDIAINFO") && on(user, "SHOW_MEDIAINFO");
    let save = chat.chat < 0 && on(bot, "SAVE_MSG");
    [(info, ("MediaInfo", "minfo:go")), (save, ("📨 Save Message", "save:copy"))]
        .into_iter()
        .filter_map(|(on, label)| on.then_some(label))
        .collect()
}

fn refused(key: &str, error: &str) -> TaskError {
    let shown = if error.is_empty() { "Check logs!" } else { error };
    TaskError::with_args(key, &[("error", shown)], error)
}

#[derive(Debug)]
enum Item<'a> {
    File(&'a FileEntry),
    Shots(Vec<&'a FileEntry>),
}

fn items(files: &[FileEntry]) -> Vec<Item<'_>> {
    let mut sorted: Vec<&FileEntry> = files.iter().collect();
    sorted.sort_by(|a, b| {
        natural(&folder(a).to_string_lossy(), &folder(b).to_string_lossy())
            .then_with(|| natural(&file_name(a), &file_name(b)))
    });
    let mut items: Vec<Item<'_>> = Vec::new();
    for entry in sorted {
        let shot = entry.origin_step == Some(StepId::Screenshots);
        match items.last_mut() {
            Some(Item::Shots(shots)) if shot && shots.first().is_some_and(|s| folder(s) == folder(entry)) => {
                shots.push(entry);
            }
            _ if shot => items.push(Item::Shots(vec![entry])),
            _ => items.push(Item::File(entry)),
        }
    }
    items
}

fn folder(entry: &FileEntry) -> PathBuf {
    entry.path.parent().map(Path::to_owned).unwrap_or_default()
}

fn file_name(entry: &FileEntry) -> String {
    entry.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn inside(folder: &Path, path: &Path) -> Option<PathBuf> {
    path.components().all(|c| matches!(c, Component::Normal(_))).then(|| folder.join(path))
}

#[derive(Debug)]
struct Done<'a> {
    entry: &'a FileEntry,
    next: Option<&'a FileEntry>,
    name: String,
    via: Via,
    reply: Option<i32>,
    result: Result<Sent, Fail>,
}

#[derive(Debug, Default)]
struct State {
    files: Vec<SentFile>,
    posted: Vec<Via>,
    total: u32,
    corrupted: u32,
    error: String,
    last: Option<(i64, i32)>,
    groups: Groups,
    parts: HashMap<PathBuf, usize>,
}

impl State {
    fn reply(&self, chat: ChatRef, origin: Option<(ChatRef, i64)>) -> Option<i32> {
        match self.last {
            Some((last, id)) => (last == chat.chat).then_some(id),
            None => origin.filter(|(c, _)| c.chat == chat.chat).and_then(|(_, m)| i32::try_from(m).ok()),
        }
    }
}

struct Run<'a> {
    sender: &'a dyn Sender,
    job: &'a UploadJob,
    ctx: &'a TaskCtx,
    chat: ChatRef,
    pm: Option<ChatRef>,
    origin: Option<(ChatRef, i64)>,
    mode: Transmission,
    session: bool,
    style: Style,
    thumbs: ThumbRequest,
    grouping: bool,
    loads: &'a Loads,
    seats: &'a [Seat],
    buttons: Vec<Label>,
}

impl<'a> Run<'a> {
    async fn send(&self, entry: &'a FileEntry, next: Option<&'a FileEntry>, reply: Option<i32>) -> Done<'a> {
        let file = file_name(entry);
        let name = caption::name(&self.style, &file);
        let body = Body::of(entry, &self.ctx.folder);
        let lease = hyper::pick(self.loads, self.seats, body.len);
        let via =
            lease.as_ref().map_or_else(|| limits::via(self.mode, body.len, self.session), |l| Via::Helper(l.seat()));
        let result = self.post(entry, &file, &name, &body, via, reply).await;
        drop(lease);
        Done { entry, next, name, via, reply, result }
    }

    async fn post(
        &self,
        entry: &FileEntry,
        file: &str,
        name: &str,
        body: &Body,
        via: Via,
        reply: Option<i32>,
    ) -> Result<Sent, Fail> {
        let source = self.job.files.source.as_ref();
        let caption = caption::caption(&self.style, file, body, entry.part.is_some(), source, self.ctx).await;
        let media = media::media(entry, &self.thumbs, self.ctx).await?;
        let thumb = media.thumbnail.as_deref().and_then(|t| inside(&self.ctx.folder, t));
        let meter = Meter::new(Arc::clone(&self.ctx.progress));
        let caption = &caption;
        let (media, thumb) = (&media, thumb.as_deref());
        let buttons = if via == Via::Bot && media.kind != LeechKind::Photo { &self.buttons[..] } else { &[] };
        let out = Outgoing { via, chat: self.chat, reply, body, name, caption, media, thumb, buttons };
        Ok(retry(|| self.sender.send(&out, &meter)).await?)
    }

    async fn finish(&self, state: &mut State, done: Done<'a>) -> Result<(), TaskError> {
        match &done.result {
            Ok(sent) => {
                let chat = Some(ChatRef { chat: sent.chat, thread: self.chat.thread });
                let (name, link) = (file_name(done.entry), sent.link.clone());
                state.files.push(SentFile { name, chat, message: i64::from(sent.id), link });
                state.posted.push(done.via);
                state.last = Some((sent.chat, sent.id));
                if self.grouping {
                    self.group(state, &done, sent).await;
                }
            }
            Err(Fail::Cancelled) => return Err(TaskError::Cancelled),
            Err(Fail::Chat(error)) if !matches!(done.via, Via::Helper(Seat::HelperBot(_) | Seat::HelperUser(_))) => {
                return Err(refused("ul_tg.refused", error));
            }
            Err(Fail::File(error) | Fail::Chat(error)) => {
                warn!(%error, file = %done.entry.path.display(), "Telegram refused the file");
                state.corrupted += 1;
                state.error.clone_from(error);
            }
        }
        if self.grouping {
            self.flush(state, &done).await;
        }
        self.remove(state, done.entry).await;
        Ok(())
    }

    async fn screenshots(&self, state: &mut State, shots: &[&FileEntry]) {
        let (chat, mut reply) = match (state.last, self.origin) {
            (Some((chat, id)), _) => (ChatRef { chat, thread: self.chat.thread }, Some(id)),
            (None, Some((chat, message))) => (chat, i32::try_from(message).ok()),
            (None, None) => (self.chat, None),
        };
        for batch in shots.chunks(10) {
            let photos: Vec<PathBuf> = batch.iter().filter_map(|e| inside(&self.ctx.folder, &e.path)).collect();
            if let Some(pm) = self.pm
                && let Err(e) = retry(|| self.sender.photos(pm, None, &photos)).await
            {
                warn!(%e, "the screenshots can't be sent to PM");
            }
            match retry(|| self.sender.photos(chat, reply, &photos)).await {
                Ok(sent) => {
                    if let Some(last) = sent.last() {
                        (reply, state.last) = (Some(last.id), Some((last.chat, last.id)));
                    }
                }
                Err(e) => warn!(%e, "the screenshots can't be sent"),
            }
        }
        for shot in shots {
            self.remove(state, shot).await;
        }
    }

    async fn remove(&self, state: &mut State, entry: &FileEntry) {
        if self.job.keep_files {
            return;
        }
        let path = match &entry.part {
            Some(part) => {
                let left = state.parts.entry(part.source.clone()).or_default();
                *left = left.saturating_sub(1);
                if *left > 0 {
                    return;
                }
                &part.source
            }
            None => &entry.path,
        };
        let Some(path) = inside(&self.ctx.folder, path) else { return };
        if let Err(e) = tokio::fs::remove_file(&path).await {
            warn!(%e, path = %path.display(), "can't delete an uploaded file");
        }
    }
}
