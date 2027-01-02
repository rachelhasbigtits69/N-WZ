//! Store links and stream and playlist links: a 128-bit token is the proof, so resolving needs no door. `store_link`,
//! `stream_mint`, `playlist_add`: make links; `stream_resolve`, `stored_message`, `playlist`: resolve, removing
//! expired; `stream_delete`: sudo only; under `DISABLE_STREAM` none are made or served, store links still work;
//! `neighbours`: previous and next; `base_url`, `stream_base`: public addresses.

use std::fmt::Write as _;
use std::path::PathBuf;

use rmlx_store::{Playlist, Poster, Record, StoreError, Stream, StreamIndex};
use rmlx_types::{Actor, ChatRef, MsgRef, OptionValue, Settings};
use tokio_util::sync::CancellationToken;

use super::{Core, CoreError};
use crate::access::gates::switches;
use crate::access::secret::{self, NoRandom};
use crate::config::base::trimmed;
use crate::config::settings::ConfigError;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mint {
    pub poster: Option<Poster>,
    pub expires: u64,
    pub playlist: Option<(String, u32)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewPlaylist {
    pub name: String,
    pub items: Vec<MsgRef>,
    pub merged: bool,
    pub durations: Vec<u64>,
    pub trims: Vec<u64>,
    pub poster: Option<Poster>,
    pub expires: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Deleted {
    Nothing,
    Stream,
    Playlist { name: String, merged: bool, links: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Neighbours {
    pub playlist: String,
    pub name: String,
    pub index: usize,
    pub total: usize,
    pub prev: Option<String>,
    pub next: Option<String>,
}

impl Core {
    pub async fn store_link(&self, message: MsgRef) -> Result<String, CoreError> {
        let mut bytes = [0u8; 16];
        let no_random = || StoreError::Io(std::io::Error::other("no randomness"));
        aws_lc_rs::rand::fill(&mut bytes).map_err(|_| ConfigError::from(no_random()))?;
        let token = bytes.iter().fold(String::with_capacity(32), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        });
        let stream = Stream { token: token.clone(), message, expires: 0, poster: None, playlist: None };
        self.tasks.store.save(&stream).await.map_err(ConfigError::from)?;
        Ok(token)
    }

    pub async fn stream_mint(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        message: MsgRef,
        mint: Mint,
    ) -> Result<String, CoreError> {
        self.check(actor, self.op("stream")?, None, chat).await?;
        switches::command("stream", &*self.config).map_err(CoreError::Refused)?;
        self.mint(message, mint).await
    }

    pub async fn stream_link(&self, message: MsgRef) -> Result<Option<(String, String)>, CoreError> {
        let Some(base) = self.base_url().filter(|_| !self.streams_off()) else { return Ok(None) };
        let token = self.mint(message, Mint::default()).await?;
        let dl = self.stream_base().unwrap_or_else(|| base.clone());
        Ok(Some((format!("{base}/xstrm/{token}"), format!("{dl}/dl/{token}"))))
    }

    fn streams_off(&self) -> bool {
        switches::command("stream", &*self.config).is_err()
    }

    pub async fn stream_resolve(&self, token: &str) -> Result<Option<Stream>, CoreError> {
        if self.streams_off() {
            return Ok(None);
        }
        self.kept_stream(token).await
    }

    async fn kept_stream(&self, token: &str) -> Result<Option<Stream>, CoreError> {
        let Some(stream) = self.tasks.store.load::<Stream>(token).await.map_err(ConfigError::from)? else {
            return Ok(None);
        };
        if stream.expires != 0 && self.auth.now() >= stream.expires {
            self.remove_stream(&stream).await?;
            return Ok(None);
        }
        Ok(Some(stream))
    }

    pub async fn stored_message(&self, token: &str) -> Result<Option<MsgRef>, CoreError> {
        Ok(self.kept_stream(token).await?.map(|s| s.message))
    }

    pub async fn playlist_add(
        &self,
        actor: &Actor,
        chat: Option<ChatRef>,
        new: NewPlaylist,
    ) -> Result<(String, Vec<String>), CoreError> {
        self.check(actor, self.op("stream")?, None, chat).await?;
        switches::command("stream", &*self.config).map_err(CoreError::Refused)?;
        let token = self.fresh::<Playlist>().await?;
        let mut streams = Vec::with_capacity(new.items.len());
        for (i, message) in new.items.iter().copied().enumerate() {
            let mint = Mint { poster: None, expires: new.expires, playlist: Some((token.clone(), i as u32)) };
            streams.push(self.mint(message, mint).await?);
        }
        let playlist = Playlist {
            token,
            streams: streams.clone(),
            expires: new.expires,
            name: new.name,
            merged: new.merged,
            durations: new.durations,
            trims: new.trims,
            poster: new.poster,
        };
        self.tasks.store.save(&playlist).await.map_err(ConfigError::from)?;
        Ok((playlist.token, streams))
    }

    pub async fn playlist(&self, token: &str) -> Result<Option<Playlist>, CoreError> {
        if self.streams_off() {
            return Ok(None);
        }
        self.kept_playlist(token).await
    }

    async fn kept_playlist(&self, token: &str) -> Result<Option<Playlist>, CoreError> {
        let Some(list) = self.tasks.store.load::<Playlist>(token).await.map_err(ConfigError::from)? else {
            return Ok(None);
        };
        if list.expires != 0 && self.auth.now() >= list.expires {
            self.remove_playlist(&list).await?;
            return Ok(None);
        }
        Ok(Some(list))
    }

    pub async fn stream_delete(&self, actor: &Actor, chat: Option<ChatRef>, token: &str) -> Result<Deleted, CoreError> {
        self.check(actor, self.op("stream_delete")?, None, chat).await?;
        if let Some(list) = self.kept_playlist(token).await? {
            let deleted = Deleted::Playlist { name: list.name.clone(), merged: list.merged, links: list.streams.len() };
            self.remove_playlist(&list).await?;
            return Ok(deleted);
        }
        match self.tasks.store.load::<Stream>(token).await.map_err(ConfigError::from)? {
            Some(stream) => {
                self.remove_stream(&stream).await?;
                Ok(Deleted::Stream)
            }
            None => Ok(Deleted::Nothing),
        }
    }

    pub async fn neighbours(&self, token: &str) -> Result<Option<Neighbours>, CoreError> {
        let Some(stream) = self.stream_resolve(token).await? else { return Ok(None) };
        let (playlist, stored) = match stream.playlist {
            Some((playlist, index)) => (playlist, index),
            None => {
                let owner = self
                    .tasks
                    .store
                    .load_all::<Playlist>()
                    .await
                    .map_err(ConfigError::from)?
                    .into_iter()
                    .find(|list| list.streams.iter().any(|t| t == token));
                let Some(owner) = owner else { return Ok(None) };
                (owner.token, 0)
            }
        };
        let Some(list) = self.playlist(&playlist).await? else { return Ok(None) };
        if list.merged || list.streams.is_empty() {
            return Ok(None);
        }
        let index = list.streams.iter().position(|t| t == token).unwrap_or(stored as usize);
        if index >= list.streams.len() {
            return Ok(None);
        }
        Ok(Some(Neighbours {
            playlist: list.token.clone(),
            name: if list.name.is_empty() { "Playlist".into() } else { list.name.clone() },
            index: index + 1,
            total: list.streams.len(),
            prev: index.checked_sub(1).and_then(|at| list.streams.get(at)).cloned(),
            next: list.streams.get(index + 1).cloned(),
        }))
    }

    async fn mint(&self, message: MsgRef, mint: Mint) -> Result<String, CoreError> {
        let plain = mint.poster.is_none() && mint.expires == 0 && mint.playlist.is_none();
        if plain {
            let key = StreamIndex::key_of(message);
            if let Some(index) = self.tasks.store.load::<StreamIndex>(&key).await.map_err(ConfigError::from)?
                && self.stream_resolve(&index.token).await?.is_some()
            {
                return Ok(index.token);
            }
        }
        let token = self.fresh::<Stream>().await?;
        self.tasks
            .store
            .save(&Stream {
                token: token.clone(),
                message,
                expires: mint.expires,
                poster: mint.poster,
                playlist: mint.playlist,
            })
            .await
            .map_err(ConfigError::from)?;
        if plain {
            let index = StreamIndex { message, token: token.clone() };
            self.tasks.store.save(&index).await.map_err(ConfigError::from)?;
        }
        Ok(token)
    }

    async fn fresh<R: Record>(&self) -> Result<String, CoreError> {
        for _ in 0..6 {
            let token = secret::token(16)?;
            if self.tasks.store.load::<R>(&token).await.map_err(ConfigError::from)?.is_none() {
                return Ok(token);
            }
        }
        Err(CoreError::Random(NoRandom))
    }

    async fn remove_stream(&self, stream: &Stream) -> Result<(), CoreError> {
        let store = &*self.tasks.store;
        store.remove::<Stream>(&stream.token).await.map_err(ConfigError::from)?;
        let key = StreamIndex::key_of(stream.message);
        if store
            .load::<StreamIndex>(&key)
            .await
            .map_err(ConfigError::from)?
            .is_some_and(|index| index.token == stream.token)
        {
            store.remove::<StreamIndex>(&key).await.map_err(ConfigError::from)?;
        }
        Ok(())
    }

    async fn remove_playlist(&self, list: &Playlist) -> Result<(), CoreError> {
        let store = &*self.tasks.store;
        for token in &list.streams {
            if let Some(stream) = store.load::<Stream>(token).await.map_err(ConfigError::from)? {
                self.remove_stream(&stream).await?;
            }
        }
        store.remove::<Playlist>(&list.token).await.map_err(ConfigError::from)?;
        Ok(())
    }

    #[must_use]
    pub fn base_url(&self) -> Option<String> {
        self.tunnel.get().or_else(|| self.text("BASE_URL")).and_then(|url| trimmed(&url))
    }

    #[must_use]
    pub fn stream_base(&self) -> Option<String> {
        self.text("STREAM_BASE_URL").and_then(|url| trimmed(&url)).or_else(|| self.base_url())
    }

    pub async fn watch_tunnel(&self, stop: &CancellationToken) {
        let path = self.text("TUNNEL_URL_FILE").map_or_else(|| PathBuf::from("data/tunnel_url.txt"), PathBuf::from);
        self.tunnel.watch(&path, stop).await;
    }

    #[cfg(test)]
    fn tunnel(&self) -> &crate::config::base::Tunnel {
        &self.tunnel
    }

    fn text(&self, key: &str) -> Option<String> {
        match self.config.get(key) {
            Some(OptionValue::Str(text)) if !text.is_empty() => Some(text),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
