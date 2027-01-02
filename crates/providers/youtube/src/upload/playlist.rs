//! The playlist a folder's videos go into. `create`: makes one; `add`: puts a video in it; `post`: the request.

use rmlx_net::header::{CONTENT_TYPE, HeaderValue};
use rmlx_net::{Method, Request, Url};
use serde_json::json;

use super::api::{Api, YtError};

pub(crate) async fn create(api: &mut Api, title: &str, description: &str, privacy: &str) -> Result<String, YtError> {
    let body = json!({
        "snippet": {"title": title, "description": description},
        "status": {"privacyStatus": privacy},
    })
    .to_string();
    let url = api.url("/youtube/v3/playlists", &[("part", "snippet,status")])?;
    let made = api.call(|| post(&url, &body)).await?;
    made["id"].as_str().map(str::to_owned).ok_or_else(|| YtError::local(format!("no id in {made}")))
}

pub(crate) async fn add(api: &mut Api, playlist: &str, video: &str) -> Result<(), YtError> {
    let body = json!({
        "snippet": {
            "playlistId": playlist,
            "resourceId": {"kind": "youtube#video", "videoId": video},
        }
    })
    .to_string();
    let url = api.url("/youtube/v3/playlistItems", &[("part", "snippet")])?;
    api.call(|| post(&url, &body)).await.map(|_| ())
}

fn post(url: &Url, body: &str) -> Request {
    let mut request = Request::new(Method::POST, url.clone());
    request.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("application/json; charset=UTF-8"));
    *request.body_mut() = Some(body.to_owned().into());
    request
}
