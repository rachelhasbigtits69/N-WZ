//! Picks the credentials and file id for a Drive link and gives access tokens. `route`, `file_id`: parse prefixes and
//! links; `Auth::load`: borrowing bot credentials needs authority; `rotate`, `reset_rotation`: service accounts;
//! `bearer`: cached token; `stored`: copied, read and deleted at once.

mod service;

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rmlx_net::google::{Access, OAuth};
use rmlx_net::{Client, Url};
use rmlx_types::{Authority, FileScope, OptionValue, Secret, StoredFile, TaskCtx, TaskError, UserId};

use crate::api::DriveError;
use crate::auth::service::Account;

const SCOPE: &str = "https://www.googleapis.com/auth/drive";
const EARLY: Duration = Duration::from_secs(225);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    Own,
    Token,
    Accounts,
    Setting,
}

pub(crate) fn route(link: &str) -> (Route, &str) {
    [("mtp:", Route::Own), ("sa:", Route::Accounts), ("tp:", Route::Token)]
        .into_iter()
        .find_map(|(prefix, route)| link.strip_prefix(prefix).map(|rest| (route, rest)))
        .unwrap_or((Route::Setting, link))
}

pub(crate) fn file_id(link: &str) -> Option<String> {
    let id_char = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_');
    let bare =
        |s: &str| matches!(s.len(), 19 | 33) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if bare(link) || matches!(link, "root" | "gdl") {
        return Some(link.to_owned());
    }
    if link.contains("folders") || link.contains("file") {
        let (_, rest) = link.split_once("https://drive.google.com/")?;
        let marker = if rest.starts_with("drive") {
            "/folders/"
        } else if rest.starts_with("file") {
            "/d/"
        } else {
            return None;
        };
        let (_, after) = rest.split_once(marker)?;
        let id: String = after.chars().take_while(|c| id_char(*c)).collect();
        return (!id.is_empty()).then_some(id);
    }
    let url = Url::parse(link).ok()?;
    let id = url.query_pairs().find(|(k, _)| k == "id").map(|(_, v)| v.into_owned())?;
    (!id.is_empty() && id.chars().all(id_char)).then_some(id)
}

enum Keys {
    OAuth(OAuth),
    Accounts { list: Vec<Account>, index: usize, tried: usize },
}

pub(crate) struct Auth {
    keys: Keys,
    access: Option<Access>,
}

impl Auth {
    pub async fn load(route: Route, ctx: &TaskCtx, authority: Authority, owner: UserId) -> Result<Self, TaskError> {
        if route != Route::Own && !authority.owner_cloud {
            return Err(TaskError::with_args("gate.owner_cloud", &[("prefix", "mtp:")], "the bot's Drive credentials"));
        }
        let accounts = match route {
            Route::Accounts => true,
            Route::Setting => ctx.settings.get("USE_SERVICE_ACCOUNTS") == Some(OptionValue::Bool(true)),
            Route::Own | Route::Token => false,
        };
        if accounts {
            let none = || TaskError::failed("dl_gdrive.no_accounts", "no .json in accounts.zip");
            let bytes = stored(ctx, StoredFile::Accounts, FileScope::Bot).await?.ok_or_else(none)?;
            let list = service::read_zip(&bytes)?;
            if list.is_empty() {
                return Err(none());
            }
            let index = random(list.len());
            tracing::info!(account = %list[index].file, "authorizing with a service account");
            return Ok(Self { keys: Keys::Accounts { list, index, tried: 1 }, access: None });
        }
        let (scope, file) = match route {
            Route::Own => (FileScope::Own, format!("tokens/{}.pickle", owner.0)),
            _ => (FileScope::Bot, "token.pickle".to_owned()),
        };
        let Some(bytes) = stored(ctx, StoredFile::TokenPickle, scope).await? else {
            return Err(TaskError::failed("dl_gdrive.no_credentials", format!("{file} not found")));
        };
        Ok(Self { keys: Keys::OAuth(rmlx_net::google::pickle::read(&bytes, &file)?), access: None })
    }

    pub fn uses_accounts(&self) -> bool {
        matches!(self.keys, Keys::Accounts { .. })
    }

    pub fn rotate(&mut self) -> bool {
        let Keys::Accounts { list, index, tried } = &mut self.keys else { return false };
        if *tried >= list.len() {
            return false;
        }
        *index = (*index + 1) % list.len();
        *tried += 1;
        self.access = None;
        tracing::info!(account = %list[*index].file, "switching service account");
        true
    }

    pub fn reset_rotation(&mut self) {
        if let Keys::Accounts { tried, .. } = &mut self.keys {
            *tried = 1;
        }
    }

    pub fn forget(&mut self) {
        self.access = None;
        if let Keys::OAuth(oauth) = &mut self.keys {
            oauth.token = None;
        }
    }

    pub async fn bearer(&mut self, http: &Client) -> Result<Secret, DriveError> {
        if let Some(access) = self.access.as_ref().filter(|a| a.until > Instant::now() + EARLY) {
            return Ok(access.token.clone());
        }
        let access = match &self.keys {
            Keys::OAuth(oauth) => match saved(oauth) {
                Some(access) => access,
                None => rmlx_net::google::refresh(http, oauth, &[]).await?,
            },
            Keys::Accounts { list, index, .. } => {
                let account = &list[*index];
                let jwt =
                    account.assertion(SCOPE, unix_now()).ok_or_else(|| DriveError::local("signing failed".into()))?;
                let form = [("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"), ("assertion", &jwt)];
                rmlx_net::google::refresh::token(http, &account.token_uri, &form).await?
            }
        };
        let token = access.token.clone();
        self.access = Some(access);
        Ok(token)
    }
}

fn saved(oauth: &OAuth) -> Option<Access> {
    let left = u64::try_from(oauth.expiry? - unix_now()).ok().filter(|left| *left > EARLY.as_secs())?;
    Some(Access { token: oauth.token.clone()?, until: Instant::now() + Duration::from_secs(left) })
}

async fn stored(ctx: &TaskCtx, file: StoredFile, scope: FileScope) -> Result<Option<Vec<u8>>, TaskError> {
    let Some(path) = ctx.files.copy_in(file, scope).await? else { return Ok(None) };
    let bytes = tokio::fs::read(&path).await;
    let _ = tokio::fs::remove_file(&path).await;
    bytes.map(Some).map_err(|e| TaskError::failed("core.unavailable", e.to_string()))
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

fn random(n: usize) -> usize {
    let mut bytes = [0; 8];
    let _ = aws_lc_rs::rand::fill(&mut bytes);
    usize::try_from(u64::from_le_bytes(bytes) % n as u64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_pick_the_credentials() {
        assert_eq!(route("mtp:abc"), (Route::Own, "abc"));
        assert_eq!(route("sa:abc"), (Route::Accounts, "abc"));
        assert_eq!(route("tp:abc"), (Route::Token, "abc"));
        assert_eq!(route("abc"), (Route::Setting, "abc"));
    }

    #[test]
    fn a_link_and_its_bare_id_give_the_same_id() {
        let id = "1AbCdEfGhIjKlMnOpQrStUvWxYz012345";
        for link in [
            id.to_owned(),
            format!("https://drive.google.com/file/d/{id}/view?usp=sharing"),
            format!("https://drive.google.com/drive/u/0/folders/{id}"),
            format!("https://drive.google.com/drive/folders/{id}?usp=drive_link"),
            format!("https://drive.google.com/open?id={id}"),
            format!("https://drive.google.com/uc?id={id}&export=download"),
            format!("https://drive.usercontent.google.com/download?id={id}&export=download"),
        ] {
            assert_eq!(file_id(&link).as_deref(), Some(id), "{link}");
        }
        assert_eq!(file_id("https://drive.google.com/drive/my-drive"), None);
        assert_eq!(file_id("https://drive.google.com/file/view"), None);
    }
}
