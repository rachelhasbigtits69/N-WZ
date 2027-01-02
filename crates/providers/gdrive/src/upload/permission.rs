//! Sets who may read an upload: `anyone` with the link, or a `reader` account.

use rmlx_net::Method;
use serde_json::{Value, json};

use crate::api::{Drive, DriveError};
use crate::upload::resumable::with_json;

pub(crate) async fn anyone(drive: &mut Drive, id: &str) -> Result<(), DriveError> {
    create(drive, id, &json!({"role": "reader", "type": "anyone"}), &[]).await
}

pub(crate) async fn reader(drive: &mut Drive, id: &str, email: &str) -> Result<(), DriveError> {
    let body = json!({"role": "reader", "type": "user", "emailAddress": email});
    create(drive, id, &body, &[("sendNotificationEmail", "false")]).await
}

async fn create(drive: &mut Drive, id: &str, body: &Value, extra: &[(&str, &str)]) -> Result<(), DriveError> {
    let mut query = vec![("supportsAllDrives", "true")];
    query.extend_from_slice(extra);
    let url = drive.url(&format!("/drive/v3/files/{id}/permissions"), &query)?;
    let body = body.to_string();
    drive.call(|| with_json(Method::POST, url.clone(), &body)).await.map(drop)
}
