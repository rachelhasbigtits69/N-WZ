//! Shared helpers for the API tests. `Hold`: a provider keeping tasks live until cancelled; `harness`,
//! `harness_with_plugins`: test cores; `Fixture`: a fake plugin host; `user`: an authorized caller; `token`: mints
//! their API token; `call`: one request through the router.

use std::sync::Arc;

use async_trait::async_trait;
use axum::body::Body;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use rmlx_engine::registry::Registry;
use rmlx_types::{
    Accept, Actor, Answer, ApprovalCard, Destination, DownloadJob, Downloaded, Downloader, EngineHint, InstallFrom,
    InstalledPlugin, Marketplace, PluginError, PluginSetting, Plugins, Prompt, Provider, Source, Surface, TaskCtx,
    TaskError, TokenScope, UploadJob, Uploaded, Uploader,
};
use serde_json::Value;

use crate::testing::{Harness, OWNER};

#[derive(Debug)]
pub struct Hold;

impl Provider for Hold {
    fn id(&self) -> &str {
        "hold"
    }
}

#[async_trait]
impl Downloader for Hold {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::Yes(1)
    }

    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError> {
        if job.source == Source::Magnet("magnet:ask".into()) {
            let prompt = Prompt::choose("tg_status.prompt.yes", vec!["a".into(), "b".into()]);
            if let Ok(Answer::Chosen(n)) = ctx.ask(prompt).await {
                ctx.progress.update_detail(|d| d.sub_name = format!("chose {n}"));
            }
        }
        ctx.cancel.cancelled().await;
        Err(TaskError::Cancelled)
    }
}

#[async_trait]
impl Uploader for Hold {
    fn accepts(&self, _: &Destination) -> Accept {
        Accept::Yes(1)
    }

    async fn upload(&self, _: &UploadJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        ctx.cancel.cancelled().await;
        Err(TaskError::Cancelled)
    }
}

pub async fn harness(config: &str) -> Harness {
    with(config, None).await
}

pub async fn harness_with_plugins(config: &str) -> Harness {
    with(config, Some(Arc::new(Fixture))).await
}

async fn with(config: &str, plugins: Option<Arc<dyn Plugins>>) -> Harness {
    let (mut downloaders, mut uploaders) = (Registry::new([]), Registry::new([]));
    downloaders.register(Arc::new(Hold) as Arc<dyn Downloader>);
    uploaders.register(Arc::new(Hold) as Arc<dyn Uploader>);
    Harness::with(config, downloaders, uploaders, plugins).await
}

#[derive(Debug)]
pub struct Fixture;

#[async_trait]
impl Plugins for Fixture {
    async fn list(&self) -> Vec<InstalledPlugin> {
        Vec::new()
    }

    async fn marketplace(&self, _: bool) -> Result<Marketplace, PluginError> {
        Ok(Marketplace::default())
    }

    async fn install(&self, _: InstallFrom, _: Option<String>) -> Result<ApprovalCard, PluginError> {
        self.card("fixture").await
    }

    async fn card(&self, name: &str) -> Result<ApprovalCard, PluginError> {
        let (version, description, author) = ("1.0.0".into(), String::new(), "rmlx".into());
        Ok(ApprovalCard { name: name.into(), version, description, author, asks: Vec::new() })
    }

    async fn approve(&self, _: &str) -> Result<(), PluginError> {
        Ok(())
    }

    async fn enable(&self, _: &str) -> Result<(), PluginError> {
        Ok(())
    }

    async fn disable(&self, _: &str) -> Result<(), PluginError> {
        Ok(())
    }

    async fn update(&self, _: &str) -> Result<ApprovalCard, PluginError> {
        Err(PluginError::Failed("no update".into()))
    }

    async fn uninstall(&self, _: &str) -> Result<(), PluginError> {
        Ok(())
    }

    async fn settings(&self, _: &str) -> Result<Vec<PluginSetting>, PluginError> {
        let token = PluginSetting {
            key: "token".into(),
            kind: "str".into(),
            description: String::new(),
            value: Some("***abcd".into()),
            default: None,
            secret: true,
            min: None,
            max: None,
            choices: Vec::new(),
        };
        Ok(vec![token])
    }

    async fn set_setting(&self, _: &str, _: &str, _: Option<String>) -> Result<(), PluginError> {
        Ok(())
    }
}

pub async fn user(h: &Harness, telegram: i64) -> Actor {
    let actor = h.actor(telegram, Surface::Web).await;
    if telegram != OWNER {
        let owner = h.actor(OWNER, Surface::Web).await;
        h.web.core.set_web(&owner, None, actor.user, true).await.unwrap();
    }
    actor
}

pub async fn token(h: &Harness, who: &Actor, scope: TokenScope) -> String {
    h.web.core.create_token(who, scope, "t", None).await.unwrap().token
}

pub async fn call(h: &Harness, token: &str, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri).header(AUTHORIZATION, format!("Bearer {token}"));
    let body = match body {
        Some(body) => {
            builder = builder.header(CONTENT_TYPE, "application/json");
            Body::from(body.to_string())
        }
        None => Body::empty(),
    };
    let response = h.send(builder.body(body).unwrap()).await;
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8_lossy(&bytes);
    let json = if text.is_empty() { Value::Null } else { serde_json::from_str(&text).unwrap() };
    (status, json)
}
