//! JDownloader's local, unauthenticated RemoteAPI on localhost. `Api`: `connect`, `linkgrabber`, `downloads`, `start`,
//! `stop`, `exit_jd`, `default_download_folder`, `call`, `call_as`: parameters go as plain JSON, unlike
//! my.jdownloader's strings of JSON; `ids`, `query_param`: build them; `slashes`: folders come with `/` on Windows
//! too; redirects are not followed.

pub(crate) mod downloads;
pub(crate) mod linkgrabber;

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};

use rmlx_net::header::{CONTENT_TYPE, HeaderValue};
use rmlx_net::{Client, Method, Request, Url};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use downloads::Downloads;
use linkgrabber::Linkgrabber;

#[derive(Debug, thiserror::Error)]
pub(crate) enum ApiError {
    #[error("JDownloader is unreachable: {0}")]
    Transport(String),
    #[error("JDownloader refused the call: {0}")]
    Remote(String),
    #[error("JDownloader's answer wasn't the shape expected: {0}")]
    Shape(String),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Package {
    #[serde(default)]
    pub(crate) uuid: i64,
    #[serde(default)]
    pub(crate) name: String,
    #[serde(default, deserialize_with = "slashes")]
    pub(crate) save_to: String,
    #[serde(default)]
    pub(crate) bytes_total: u64,
    #[serde(default)]
    pub(crate) bytes_loaded: u64,
    #[serde(default = "one")]
    pub(crate) online_count: u64,
    #[serde(default)]
    pub(crate) offline_count: u64,
    #[serde(default)]
    pub(crate) unknown_count: u64,
    #[serde(default)]
    pub(crate) temp_unknown_count: u64,
    #[serde(default)]
    pub(crate) speed: u64,
    #[serde(default)]
    pub(crate) eta: i64,
    #[serde(default)]
    pub(crate) status: String,
    #[serde(default = "enabled")]
    pub(crate) enabled: bool,
    #[serde(default)]
    pub(crate) finished: bool,
}

fn slashes<'de, D: Deserializer<'de>>(folder: D) -> Result<String, D::Error> {
    let folder = String::deserialize(folder)?;
    Ok(if cfg!(windows) { folder.replace('\\', "/") } else { folder })
}

fn one() -> u64 {
    1
}

fn enabled() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Link {
    #[serde(default)]
    pub(crate) uuid: i64,
    #[serde(default)]
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) availability: String,
    #[serde(default)]
    pub(crate) status: String,
    #[serde(default)]
    pub(crate) bytes_total: u64,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PackageQuery {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) bytes_total: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) bytes_loaded: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) save_to: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) available_online_count: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) available_offline_count: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) available_temp_unknown_count: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) available_unknown_count: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) enabled: bool,
    #[serde(rename = "packageUUIDs", skip_serializing_if = "Vec::is_empty")]
    pub(crate) package_uuids: Vec<i64>,
    #[serde(rename = "maxResults", skip_serializing_if = "Option::is_none")]
    pub(crate) max_results: Option<i64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) running: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) speed: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) eta: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) status: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) hosts: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) finished: bool,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LinkQuery {
    #[serde(rename = "packageUUIDs", skip_serializing_if = "Vec::is_empty")]
    pub(crate) package_uuids: Vec<i64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) availability: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) status: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) name: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) bytes_total: bool,
}

#[derive(Debug)]
pub(crate) struct Api {
    http: Client,
    port: u16,
    rid: AtomicU64,
}

impl Api {
    pub(crate) fn connect(port: u16) -> Result<Self, ApiError> {
        let http = Client::trusted(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
            .map_err(|error| ApiError::Transport(error.to_string()))?;
        Ok(Self { http, port, rid: AtomicU64::new(0) })
    }

    pub(crate) fn linkgrabber(&self) -> Linkgrabber<'_> {
        Linkgrabber(self)
    }

    pub(crate) fn downloads(&self) -> Downloads<'_> {
        Downloads(self)
    }

    pub(crate) async fn start(&self) -> Result<(), ApiError> {
        self.call("/downloadcontroller/start", vec![]).await?;
        Ok(())
    }

    pub(crate) async fn stop(&self) -> Result<(), ApiError> {
        self.call("/downloadcontroller/stop", vec![]).await?;
        Ok(())
    }

    pub(crate) async fn exit_jd(&self) -> Result<(), ApiError> {
        self.call("/system/exitJD", vec![]).await?;
        Ok(())
    }

    pub(crate) async fn default_download_folder(&self) -> Result<String, ApiError> {
        let interface = json!("org.jdownloader.settings.GeneralSettings");
        let key = json!("DefaultDownloadFolder");
        let folder = self.call("/config/get", vec![interface, Value::Null, key]).await?;
        slashes(folder).map_err(|error| ApiError::Shape(error.to_string()))
    }

    pub(crate) async fn call(&self, path: &str, params: Vec<Value>) -> Result<Value, ApiError> {
        let rid = self.rid.fetch_add(1, Ordering::Relaxed) + 1;
        let request_body = json!({"url": path, "params": params, "rid": rid, "apiVer": 1});
        let body = serde_json::to_vec(&request_body).map_err(|error| ApiError::Shape(error.to_string()))?;
        let url = Url::parse(&format!("http://127.0.0.1:{}{path}", self.port))
            .map_err(|error| ApiError::Transport(error.to_string()))?;
        let mut request = Request::new(Method::POST, url);
        request.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        *request.body_mut() = Some(body.into());
        let response = self.http.execute(request).await.map_err(|error| ApiError::Transport(error.to_string()))?;
        let status = response.status();
        let text = response.text().await.map_err(|error| ApiError::Transport(error.to_string()))?;
        if !status.is_success() {
            return Err(ApiError::Remote(format!("{} {text}", status.as_u16())));
        }
        let answer: Value = serde_json::from_str(&text).map_err(|error| ApiError::Shape(error.to_string()))?;
        let object = answer.as_object().ok_or_else(|| ApiError::Shape("not a JSON object".into()))?;
        if let (Some(kind), None) = (object.get("type"), object.get("data")) {
            let src = object.get("src").and_then(Value::as_str).unwrap_or_default();
            return Err(ApiError::Remote(format!("{} ({src})", kind.as_str().unwrap_or_default())));
        }
        object.get("data").cloned().ok_or_else(|| ApiError::Shape("no data in the answer".into()))
    }

    pub(crate) async fn call_as<T: DeserializeOwned>(&self, path: &str, params: Vec<Value>) -> Result<T, ApiError> {
        let data = self.call(path, params).await?;
        serde_json::from_value(data).map_err(|error| ApiError::Shape(error.to_string()))
    }
}

fn ids(list: &[i64]) -> Value {
    Value::Array(list.iter().map(|id| json!(id)).collect())
}

fn query_param(query: impl Serialize) -> Result<Value, ApiError> {
    serde_json::to_value(query).map_err(|error| ApiError::Shape(error.to_string()))
}

#[cfg(test)]
mod tests {
    use base64::Engine as _;
    use serde_json::json;

    use super::{Api, ApiError, PackageQuery};
    use crate::download::api::linkgrabber::AddLinks;
    use crate::download::testing::Fake;

    #[tokio::test]
    async fn the_client_follows_no_redirect_off_the_daemon() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        async fn serve(answer: String) -> u16 {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let _ = stream.read(&mut [0; 4096]).await;
                let _ = stream.write_all(answer.as_bytes()).await;
            });
            port
        }
        let other =
            serve("HTTP/1.1 200 OK\r\nContent-Length: 12\r\nConnection: close\r\n\r\n{\"data\":\"1\"}".into()).await;
        let moved = format!(
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://127.0.0.1:{other}/jd/version\r\n\
             Content-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let daemon = serve(moved).await;
        let refused = Api::connect(daemon).unwrap().call("/jd/version", Vec::new()).await.unwrap_err();
        assert!(matches!(refused, ApiError::Transport(_)), "{refused:?}");
    }

    #[tokio::test]
    async fn calls_match_the_myjd_wire_format() {
        let fake = Fake::start();
        let api = Api::connect(fake.port).unwrap();
        let add = || AddLinks {
            links: "https://x/y".into(),
            deep_decrypt: true,
            auto_extract: false,
            overwrite_packagizer_rules: false,
        };
        let lg = api.linkgrabber();

        lg.add_links(add()).await.unwrap();
        lg.add_links(add()).await.unwrap();
        let calls = fake.calls("/linkgrabberv2/addLinks");
        assert_eq!(calls[0]["rid"].as_u64(), Some(1));
        let sent = &calls[0]["params"][0];
        assert_eq!(sent["links"].as_str(), Some("https://x/y"));
        assert_eq!(sent["deepDecrypt"].as_bool(), Some(true));
        assert_eq!(sent["autoExtract"].as_bool(), Some(false));
        assert_eq!(sent["overwritePackagizerRules"].as_bool(), Some(false));
        assert_eq!(sent["autostart"].as_bool(), Some(false));
        assert_eq!(calls[1]["rid"].as_u64(), Some(2));

        lg.add_dlc(b"dlc-bytes").await.unwrap();
        let params = &fake.calls("/linkgrabberv2/addContainer")[0]["params"];
        assert_eq!(params[0].as_str(), Some("DLC"));
        let b64 = base64::engine::general_purpose::STANDARD.encode("dlc-bytes");
        assert_eq!(params[1].as_str(), Some(format!("data:;base64,{b64}").as_str()));

        lg.remove_links(&[], &[7, 9]).await.unwrap();
        let params = &fake.calls("/linkgrabberv2/removeLinks")[0]["params"];
        assert_eq!(params[0], json!([]));
        assert_eq!(params[1], json!([7, 9]));

        fake.answer("/linkgrabberv2/queryPackages", json!([{"uuid": 5, "name": "p", "saveTo": "/d"}]));
        let packages = lg.query_packages(&PackageQuery::default()).await.unwrap();
        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0].uuid, 5);
        assert_eq!(packages[0].name, "p");
        assert_eq!(packages[0].online_count, 1);

        fake.fail("/linkgrabberv2/setDownloadDirectory", "UNKNOWN");
        let error = lg.set_download_directory("/d/secret", &[1]).await.err().unwrap();
        assert!(matches!(error, ApiError::Remote(_)));
        assert!(!error.to_string().contains("secret"));
    }
}
