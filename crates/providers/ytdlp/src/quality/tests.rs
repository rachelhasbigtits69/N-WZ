//! Tests that a trimmed probe gives the expected buttons and scripted answers walk the menus.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use rmlx_testkit::Env;
use rmlx_types::{Answer, AskError, Asker, Prompt, TaskError, TaskId};
use serde_json::{Value, json};

use super::{Act, Formats, Menu, ask, main};

fn video() -> Value {
    json!({"formats": [
        {"format_id": "sb0", "ext": "mhtml", "video_ext": "none", "acodec": "none", "resolution": "storyboard"},
        {"format_id": "140", "ext": "m4a", "audio_ext": "m4a", "video_ext": "none", "acodec": "mp4a.40.2",
         "resolution": "audio only", "tbr": 129.5, "filesize": 3_400_000},
        {"format_id": "251", "ext": "webm", "audio_ext": "webm", "video_ext": "none", "acodec": "opus",
         "resolution": "audio only", "tbr": 135.1, "filesize_approx": 3_500_000},
        {"format_id": "136", "ext": "mp4", "video_ext": "mp4", "acodec": "none", "height": 720, "fps": 30,
         "vcodec": "avc1.64001f", "tbr": 1_200, "filesize": 30_000_000},
        {"format_id": "398", "ext": "mp4", "video_ext": "mp4", "acodec": "none", "height": 720, "fps": 30,
         "vcodec": "av01.0.05M.08", "tbr": 1_000.25, "filesize": 9_000_000},
        {"format_id": "247", "ext": "webm", "video_ext": "webm", "acodec": "none", "height": 720, "fps": 25.0,
         "tbr": 900}
    ]})
}

fn texts(menu: &Menu) -> Vec<&str> {
    menu.buttons.iter().map(|(text, _)| text.as_str()).collect()
}

#[test]
fn one_video_gives_a_button_per_height_and_the_rest_behind_all_formats() {
    let probe = video();
    let formats = Formats::new(&probe);
    let menu = main(&probe, &formats);
    let first = ["Best quality", "720p  ·  31.85 MB", "MP3", "Best audio", "Other audio", "All formats", "Cancel"];
    assert_eq!(texts(&menu), first);
    assert_eq!((menu.key, menu.columns, menu.footer), ("dl_ytdlp.quality.video", 2, 2));
    assert_eq!(menu.buttons[1].1, Act::Pick("136+ba[ext=m4a]/b[height=?720]".into()), "H.264 wins over a later AV1");

    let every = formats.every();
    let all = ["mp4a.40.2-m4a  ·  3.24 MB", "opus-webm  ·  3.34 MB", "720p30-mp4", "720p25.0-webm", "← Back", "Cancel"];
    assert_eq!(texts(&every), all);
    let rates = formats.rates(2);
    assert_eq!(texts(&rates), ["1200K  ·  28.61 MB", "1000.25K  ·  8.58 MB", "← Back", "Cancel"]);
    assert_eq!(rates.buttons[0].1, Act::Pick("136+ba[ext=m4a]/b[height=?720]".into()));
    assert_eq!(rates.buttons[2].1, Act::Every);
}

struct Scripted(Mutex<(Vec<usize>, Vec<Prompt>)>);

#[async_trait]
impl Asker for Scripted {
    async fn ask(&self, _: TaskId, prompt: Prompt) -> Result<Answer, AskError> {
        let mut state = self.0.lock().map_err(|_| AskError::Cancelled)?;
        state.1.push(prompt);
        if state.0.is_empty() { Err(AskError::Timeout) } else { Ok(Answer::Chosen(state.0.remove(0))) }
    }
}

#[tokio::test]
async fn scripted_answers_walk_the_menus() {
    let env = Env::start().await.unwrap();
    let playlist = json!({"_type": "playlist", "entries": []});
    let asker = Arc::new(Scripted(Mutex::new((vec![4], Vec::new()))));
    let ctx = env.ctx_asking(asker.clone());
    let picked = "bv*[height<=?720][ext=mp4]+ba[ext=m4a]/bv*[height<=?720]+ba/b[height<=?720]";
    assert_eq!(ask(&ctx, &playlist).await.unwrap(), picked);
    let first = asker.0.lock().unwrap().1[0].clone();
    let Prompt::Choose { key, options, columns, footer, timeout, .. } = first else { panic!("{first:?}") };
    assert_eq!((key.as_str(), options.len(), columns, footer), ("dl_ytdlp.quality.playlist", 13, 3, 1));
    assert!(timeout.is_some_and(|t| t.as_secs() <= 120));

    let asker = Arc::new(Scripted(Mutex::new((vec![5, 4, 4, 2, 11, 4, 0], Vec::new()))));
    let ctx = env.ctx_asking(asker.clone());
    assert_eq!(ask(&ctx, &video()).await.unwrap(), "ba/b-opus-0");
    let asker = Arc::new(Scripted(Mutex::new((vec![6], Vec::new()))));
    assert_eq!(ask(&env.ctx_asking(asker), &video()).await, Err(TaskError::Cancelled));
}
