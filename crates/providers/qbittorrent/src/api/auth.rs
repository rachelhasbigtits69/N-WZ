//! qBittorrent WebUI login. `login`: signs in as `admin` with the supervisor's secret, returns the session cookie
//! (5.3 answers with an empty body, older ones with `Ok.`), then applies `QBIT_OPTIONS`; `post`: builds a form request.

use rmlx_net::header::{CONTENT_TYPE, HeaderValue, SET_COOKIE};
use rmlx_net::{Method, Request};
use serde_json::Value;

use super::{Api, ApiError, Form, encode, transport};

fn post(api: &Api, path: &str, form: &Form) -> Result<Request, ApiError> {
    let (kind, body) = encode(form);
    let mut request = Request::new(Method::POST, api.base.join(path).map_err(transport)?);
    request.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_str(&kind).map_err(transport)?);
    *request.body_mut() = Some(body.into());
    Ok(request)
}

pub(super) async fn login(api: &Api) -> Result<HeaderValue, ApiError> {
    let form = Form::of(&[("username", "admin"), ("password", api.password.expose())]);
    let response = api.send(post(api, "auth/login", &form)?, None).await?;
    let cookie = response
        .headers()
        .get(SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .and_then(|pair| HeaderValue::from_str(pair.trim()).ok());
    let text = super::text(response).await?;
    match cookie {
        Some(mut cookie) if matches!(text.trim(), "Ok." | "") => {
            cookie.set_sensitive(true);
            let preferences = crate::daemon::preferences(&*api.settings);
            if !preferences.is_empty() {
                let json = Value::Object(preferences).to_string();
                let sent = api.send(post(api, "app/setPreferences", &Form::of(&[("json", &json)]))?, Some(&cookie));
                if let Err(error) = super::text(sent.await?).await {
                    tracing::warn!(%error, "qBittorrent refused QBIT_OPTIONS");
                }
            }
            Ok(cookie)
        }
        _ => Err(ApiError::Status { status: 403, text: format!("login refused: {text}") }),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use rmlx_types::{OptionValue, Secret, Settings};

    use crate::api::Api;
    use crate::testing::{Fake, PASSWORD};

    struct Options(Mutex<&'static str>);

    impl Settings for Options {
        fn get(&self, key: &str) -> Option<OptionValue> {
            let pair = *self.0.lock().unwrap();
            (key == "QBIT_OPTIONS").then(|| OptionValue::List(vec![OptionValue::Str(pair.into())]))
        }
    }

    #[tokio::test]
    async fn a_login_after_an_edit_sends_the_edited_options() {
        let fake = Fake::start();
        let options = Arc::new(Options(Mutex::new("max_ratio=1")));
        let api = Api::connect(fake.port, &Secret::new(PASSWORD), Arc::clone(&options) as _).await.unwrap();
        *options.0.lock().unwrap() = "max_ratio=2";
        fake.expire();
        api.get("app/version", &[]).await.unwrap();
        let sent = fake.called("app/setPreferences").await;
        assert!(sent.contains("max_ratio%22%3A2"), "{sent}");
    }
}
