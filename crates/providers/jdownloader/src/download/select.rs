//! File selection (`-s`) for JDownloader. `ask`: asks the user which of the packages' links to keep as a `SelectFiles`
//! prompt and removes the rest from the linkgrabber.

use std::path::PathBuf;

use rmlx_types::{Answer, Prompt, PromptFile, TaskCtx, TaskError};

use super::api::{Api, LinkQuery};
use super::{failed, folder_packages};

pub(super) async fn ask(api: &Api, ctx: &TaskCtx, folder: &str, packages: Vec<i64>) -> Result<Vec<i64>, TaskError> {
    let grabber = api.linkgrabber();
    let query = LinkQuery { package_uuids: packages, name: true, bytes_total: true, ..LinkQuery::default() };
    let links = grabber.query_links(&query).await.map_err(failed)?;
    let files: Vec<PromptFile> =
        links.iter().map(|link| PromptFile { path: PathBuf::from(&link.name), size: link.bytes_total }).collect();
    let chosen = match ctx.ask(Prompt::SelectFiles(files)).await? {
        Answer::Selected(chosen) => chosen,
        other => return Err(TaskError::failed("dl_jd.none_selected", format!("{other:?} selects no file"))),
    };
    let kept = |index: usize| chosen.contains(&index) && index < links.len();
    let unselected: Vec<i64> =
        links.iter().enumerate().filter(|(index, _)| !kept(*index)).map(|(_, link)| link.uuid).collect();
    if !unselected.is_empty() {
        grabber.remove_links(&unselected, &[]).await.map_err(failed)?;
    }
    let online = folder_packages(api, folder, false).await?;
    if online.is_empty() {
        return Err(TaskError::failed("dl_jd.select_removed", "Select: This Download have been removed manually!"));
    }
    let size: u64 = links.iter().enumerate().filter(|(index, _)| kept(*index)).map(|(_, link)| link.bytes_total).sum();
    ctx.progress.set_total(size);
    Ok(online)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rmlx_testkit::Env;
    use rmlx_types::{Answer, AskError, Asker, Prompt, TaskId};
    use serde_json::json;

    use super::ask;
    use crate::download::api::Api;
    use crate::download::testing::Fake;

    const FOLDER: &str = "/down/1";

    fn fake(packages: serde_json::Value) -> (Fake, Api) {
        let fake = Fake::start();
        fake.answer(
            "/linkgrabberv2/queryLinks",
            json!([
                { "uuid": 11, "name": "a.mkv", "bytesTotal": 100 },
                { "uuid": 12, "name": "b.mkv", "bytesTotal": 200 },
                { "uuid": 13, "name": "c.mkv", "bytesTotal": 300 },
            ]),
        );
        fake.answer("/linkgrabberv2/queryPackages", packages);
        let port = fake.port;
        (fake, Api::connect(port).unwrap())
    }

    struct Pick {
        expected: Vec<(String, u64)>,
        indexes: Vec<usize>,
    }

    #[async_trait::async_trait]
    impl Asker for Pick {
        async fn ask(&self, _: TaskId, prompt: Prompt) -> Result<Answer, AskError> {
            match prompt {
                Prompt::SelectFiles(files) => {
                    let files: Vec<_> = files.iter().map(|f| (f.path.to_string_lossy().into_owned(), f.size)).collect();
                    assert_eq!(files, self.expected);
                    Ok(Answer::Selected(self.indexes.clone()))
                }
                _ => Err(AskError::Timeout),
            }
        }
    }

    fn pick(indexes: &[usize]) -> Arc<Pick> {
        Arc::new(Pick {
            expected: vec![("a.mkv".into(), 100), ("b.mkv".into(), 200), ("c.mkv".into(), 300)],
            indexes: indexes.to_vec(),
        })
    }

    #[tokio::test]
    async fn a_answering_0_and_2_removes_only_link_1() {
        let (fake, api) = fake(json!([{ "uuid": 7, "saveTo": FOLDER }]));
        let env = Env::start().await.unwrap();
        let ctx = env.ctx_asking(pick(&[0, 2]));

        let packages = ask(&api, &ctx, FOLDER, vec![7]).await.unwrap();

        assert_eq!(packages, vec![7]);
        assert_eq!(fake.removed(), [("[12]".to_owned(), "[]".to_owned())]);
        assert_eq!(ctx.progress.snapshot().total, 400);
    }

    #[tokio::test]
    async fn b_another_answer_selects_no_file() {
        let (fake, api) = fake(json!([{ "uuid": 7, "saveTo": FOLDER }]));
        let env = Env::start().await.unwrap();
        let ctx = env.ctx_asking(Arc::new(Other));

        let error = ask(&api, &ctx, FOLDER, vec![7]).await.unwrap_err();

        assert_eq!(error, rmlx_types::TaskError::failed("dl_jd.none_selected", "Chosen(0) selects no file"));
        assert!(fake.removed().is_empty());
    }

    #[tokio::test]
    async fn c_no_package_left_under_the_folder_fails() {
        let (fake, api) = fake(json!([{ "uuid": 7, "saveTo": "/down/other" }]));
        let env = Env::start().await.unwrap();
        let ctx = env.ctx_asking(pick(&[0]));

        let error = ask(&api, &ctx, FOLDER, vec![7]).await.unwrap_err();

        assert_eq!(
            error,
            rmlx_types::TaskError::failed("dl_jd.select_removed", "Select: This Download have been removed manually!")
        );
        assert_eq!(fake.removed(), [("[12,13]".to_owned(), "[]".to_owned())]);
    }

    struct Other;

    #[async_trait::async_trait]
    impl Asker for Other {
        async fn ask(&self, _: TaskId, _: Prompt) -> Result<Answer, AskError> {
            Ok(Answer::Chosen(0))
        }
    }
}
