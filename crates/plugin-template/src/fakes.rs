//! Data behind the mock imports. `Fakes`: canned answers before a call, records of what the plugin did after;
//! `answer`, `complete`, `tool`: script HTTP, AI and tool results; `Answer`, `ToolRun`: their shapes.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;

use rmlx_plugin_api::host::http::Method;
use rmlx_plugin_api::host::log::Level;
use rmlx_plugin_api::manifest::Value;

/// One recorded HTTP answer, given to every request with this method and this exact URL.
///
/// For a plain `GET` with status 200, [`Fakes::answer`] is shorter.
///
/// ```
/// use rmlx_plugin_template::http::Method;
/// use rmlx_plugin_template::{Answer, Fakes};
///
/// let mut fakes = Fakes::default();
/// fakes.answers.push(Answer {
///     method: Method::Post,
///     url: "https://api.example.com/files".into(),
///     status: 429,
///     headers: vec![("retry-after".into(), "30".into())],
///     body: b"slow down".to_vec(),
/// });
/// ```
#[derive(Debug, Clone)]
pub struct Answer {
    /// The method the request must have.
    pub method: Method,
    /// The whole URL the request must have, compared as text: the scheme, the query and its order count.
    pub url: String,
    /// The status code. A 404 or 500 still reaches the plugin as a response, not as an error.
    pub status: u16,
    /// The headers, passed on as they are. The bot gives a plugin lowercase names, so write them in lowercase. A
    /// `location` header with a 3xx status is a redirect, which the mock follows unless the plugin asked it not to.
    pub headers: Vec<(String, String)>,
    /// The response body.
    pub body: Vec<u8>,
}

/// What a program gives back when the plugin runs it. The default is a silent success.
///
/// For a program that prints something and succeeds, [`Fakes::tool`] is shorter.
///
/// ```
/// use rmlx_plugin_template::{Fakes, ToolRun};
///
/// let mut fakes = Fakes::default();
/// let broken = ToolRun { code: 1, stderr: b"moov atom not found".to_vec(), ..ToolRun::default() };
/// fakes.tools.insert("ffprobe".into(), broken);
/// ```
#[derive(Debug, Clone, Default)]
pub struct ToolRun {
    /// The exit code. A code other than 0 still reaches the plugin as an output, not as an error.
    pub code: i32,
    /// What the program printed.
    pub stdout: Vec<u8>,
    /// What the program printed as errors.
    pub stderr: Vec<u8>,
}

/// The outside world as the plugin sees it, in [`Mock::fakes`](crate::Mock::fakes).
///
/// Fill in the answers before a call and read the records after it. Everything stays between calls: answers can be used
/// again, and records grow until you clear them. The guide's [fakes page](crate::guide::fakes) has an example of each.
///
/// | Set before a call | Read after a call |
/// |---|---|
/// | `answers`, `completions`, `tools`, `settings`, `choices` | `requests`, `prompts`, `runs`, `logs`, `progress` |
/// | `cancelled` | |
/// | `kv`, files in `task_folder` and `data_folder` | the same three |
#[derive(Debug, Default)]
pub struct Fakes {
    /// The HTTP answers. The first one with the request's method and URL is used, every time. A request without an
    /// answer ends in an error with the kind `NotFound`.
    pub answers: Vec<Answer>,
    /// The AI's answers by prompt. The prompt must match exactly.
    pub completions: BTreeMap<String, String>,
    /// Every prompt the plugin sent to the AI, answered or not. Prompts refused for a missing permission aren't here.
    pub prompts: Vec<String>,
    /// Every request to a declared host, redirects included, answered or not. Each is the method and the URL **in
    /// capitals**: `METHOD::GET HTTPS://EXAMPLE.COM/A?B=1`. Headers and bodies aren't recorded.
    pub requests: Vec<String>,
    /// The plugin's stored values. Set some to test a plugin that has run before.
    pub kv: BTreeMap<String, String>,
    /// The owner's settings. A key that isn't here has the `default` from the manifest's `config_schema`, if it has
    /// one. Neither the key nor the type of the value is checked against the schema.
    pub settings: BTreeMap<String, Value>,
    /// What each program does, by its name. A program that isn't here is "not installed".
    pub tools: BTreeMap<String, ToolRun>,
    /// Every program run: its name and its arguments. A file argument is the file's full path on this machine.
    pub runs: Vec<(String, Vec<String>)>,
    /// Every log line with its level.
    pub logs: Vec<(Level, String)>,
    /// Every progress report: the bytes done and the total, if the plugin gave one.
    pub progress: Vec<(u64, Option<u64>)>,
    /// The options the user picks when the plugin asks, counted from 0. Each question takes the first one off. With
    /// none left, the question ends in an error with the kind `Timeout`.
    pub choices: VecDeque<u32>,
    /// `true` makes this a cancelled task: HTTP requests, program runs and questions end in an error with the kind
    /// `Cancelled`, and `task::cancelled()` answers `true`. It stays set until you change it.
    pub cancelled: bool,
    /// The task's folder, a real one in the system's temporary folder. Write input files here and read results from it.
    /// It is deleted with the [`Mock`](crate::Mock). Don't point it elsewhere: a plugin can delete what is in it.
    pub task_folder: PathBuf,
    /// The plugin's own data folder, a real one next to [`task_folder`](Self::task_folder), also deleted with the
    /// [`Mock`](crate::Mock).
    pub data_folder: PathBuf,
}

impl Fakes {
    /// Answers a `GET` of exactly `url` with `body` and status 200.
    ///
    /// The first answer for a URL wins. To change it, clear [`answers`](Self::answers) first.
    ///
    /// ```
    /// # let mut fakes = rmlx_plugin_template::Fakes::default();
    /// fakes.answer("https://api.example.com/files?id=1", r#"{"name":"a.zip"}"#);
    /// # assert_eq!((fakes.answers.len(), fakes.answers[0].status), (1, 200));
    /// ```
    pub fn answer(&mut self, url: &str, body: impl Into<Vec<u8>>) {
        self.answers.push(Answer {
            method: Method::Get,
            url: url.into(),
            status: 200,
            headers: Vec::new(),
            body: body.into(),
        });
    }

    /// Makes the AI answer exactly `prompt` with `answer`. A second answer for the same prompt replaces the first.
    pub fn complete(&mut self, prompt: &str, answer: &str) {
        self.completions.insert(prompt.into(), answer.into());
    }

    /// Makes the program `tool` print `stdout` and end with code 0, whatever its arguments. A second call for the same
    /// program replaces the first.
    pub fn tool(&mut self, tool: &str, stdout: impl Into<Vec<u8>>) {
        self.tools.insert(tool.into(), ToolRun { code: 0, stdout: stdout.into(), stderr: Vec::new() });
    }
}
