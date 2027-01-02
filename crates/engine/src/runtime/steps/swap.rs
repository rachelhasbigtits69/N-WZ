//! `-ns`, `NAME_SWAP` and the `MIRROR_*` names: regex rules renaming each file's stem, matching Python's behaviour,
//! then a mirror's prefix and suffix. `Names::of`: the task's rules, prefix and suffix; `Names::all`: every file's new
//! name, off the runtime since a pattern may be slow; `plain`: a rule never moves a file out of its folder; `taken`:
//! nor over another file, even one differing only in case; `Rules::swap`: applies rules, leaving the name on a bad
//! rule, overlong result or catastrophic pattern; `bad_rule`: the first rule that can't work, for the settings;
//! `split_ext`, `expand`: Python's splitext and replacement template.

use std::path::{Component, Path};

use async_trait::async_trait;
use fancy_regex::{Captures, Regex, RegexBuilder};
use rmlx_types::{Destination, FileEntry, FileSet, OptionValue, Step, StepId, TaskCtx, TaskError, TaskView};
use tracing::warn;

const BACKTRACK_LIMIT: usize = 100_000;
const MAX_NAME: usize = 255;

pub(super) struct Swap;

#[derive(Default)]
struct Names {
    rules: String,
    prefix: String,
    suffix: String,
}

impl Names {
    fn of(task: TaskView<'_>) -> Self {
        let text = |key: &str| match task.settings.get(key) {
            Some(OptionValue::Str(text)) => text,
            _ => String::new(),
        };
        let own = task.spec.opts.name_swap.clone();
        if matches!(task.spec.dest, Destination::Telegram { .. }) {
            return Self { rules: own.unwrap_or_else(|| text("NAME_SWAP")), ..Self::default() };
        }
        let rules = own.unwrap_or_else(|| {
            Some(text("MIRROR_NAME_SWAP")).filter(|t| !t.is_empty()).unwrap_or_else(|| text("NAME_SWAP"))
        });
        Self { rules, prefix: untagged(&text("MIRROR_PREFIX")), suffix: untagged(&text("MIRROR_SUFFIX")) }
    }

    fn is_empty(&self) -> bool {
        self.rules.is_empty() && self.prefix.is_empty() && self.suffix.is_empty()
    }

    fn all(&self, names: &[String]) -> Vec<Option<String>> {
        let rules = match self.rules.as_str() {
            "" => None,
            rules => match Rules::of(rules) {
                None => return vec![None; names.len()],
                rules => rules,
            },
        };
        names.iter().map(|name| self.apply(rules.as_ref(), name)).collect()
    }

    fn apply(&self, rules: Option<&Rules>, name: &str) -> Option<String> {
        let name = rules.map_or_else(|| Some(name.to_owned()), |rules| rules.swap(name))?;
        let prefix = if name.starts_with(&self.prefix) { "" } else { &self.prefix };
        let (stem, ext) = split_ext(&name);
        Some(format!("{prefix}{stem}{}{ext}", self.suffix)).filter(|n| n.len() <= MAX_NAME)
    }
}

fn untagged(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, tag)) = rest.split_once('<') {
        let Some((_, after)) = tag.split_once('>') else { break };
        out.push_str(before);
        rest = after;
    }
    out.push_str(rest);
    out.replace("\\s", " ")
}

#[async_trait]
impl Step for Swap {
    fn id(&self) -> StepId {
        StepId::NameSwap
    }

    fn wanted(&self, task: TaskView<'_>) -> bool {
        !Names::of(task).is_empty()
    }

    async fn run(&self, task: TaskView<'_>, ctx: &TaskCtx, mut files: FileSet) -> Result<FileSet, TaskError> {
        let rules = Names::of(task);
        let name = |e: &FileEntry| e.path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_owned();
        let names: Vec<_> = files.files.iter().filter(|e| e.part.is_none()).map(name).collect();
        let named = tokio::task::spawn_blocking(move || rules.all(&names).into_iter().zip(names).collect::<Vec<_>>());
        let named = named.await.map_err(|e| TaskError::failed("pipeline.panicked", e.to_string()))?;
        for (entry, (swapped, name)) in files.files.iter_mut().filter(|e| e.part.is_none()).zip(named) {
            let (Some(swapped), name) = (swapped, name.as_str()) else { continue };
            if swapped == name {
                continue;
            }
            if !plain(&swapped) {
                warn!(file = name, "name swap: not a file name");
                continue;
            }
            let to = entry.path.with_file_name(&swapped);
            let (from, target) = (ctx.folder.join(&entry.path), ctx.folder.join(&to));
            if taken(&from, &target).await {
                warn!(file = name, "name swap: the name is taken");
                continue;
            }
            match tokio::fs::rename(from, target).await {
                Ok(()) => entry.path = to,
                Err(error) => warn!(%error, file = name, "name swap"),
            }
        }
        Ok(files)
    }
}

async fn taken(from: &Path, to: &Path) -> bool {
    match (tokio::fs::canonicalize(from).await, tokio::fs::canonicalize(to).await) {
        (_, Err(error)) if error.kind() == std::io::ErrorKind::NotFound => false,
        (Ok(from), Ok(to)) => from != to,
        _ => true,
    }
}

fn plain(name: &str) -> bool {
    !name.contains(['/', '\\'])
        && matches!(Path::new(name).components().collect::<Vec<_>>()[..], [Component::Normal(n)] if n == name)
}

struct Rules {
    site: Regex,
    rules: Vec<Rule>,
}

struct Rule {
    regex: Regex,
    replacement: String,
    count: usize,
}

impl Rules {
    fn of(rules: &str) -> Option<Self> {
        let site = RegexBuilder::new(r"www\S+").build().ok()?;
        Some(Self { site, rules: rules.split('|').map(Rule::of).collect::<Option<_>>()? })
    }

    fn swap(&self, name: &str) -> Option<String> {
        let (stem, ext) = split_ext(name);
        let mut stem = self.site.replace_all(stem, "").into_owned();
        for Rule { regex, replacement, count } in &self.rules {
            let mut out = String::with_capacity(stem.len());
            let mut last = 0;
            for (n, found) in regex.captures_iter(stem.as_str()).enumerate() {
                if *count > 0 && n == *count {
                    break;
                }
                let found = found.inspect_err(|error| warn!(%error, pattern = regex.as_str(), "name swap")).ok()?;
                let whole = found.get(0)?;
                out.push_str(&stem[last..whole.start()]);
                expand(&found, replacement, &mut out)?;
                last = whole.end();
            }
            out.push_str(&stem[last..]);
            stem = out;
            if stem.len() + ext.len() > MAX_NAME {
                warn!(name = stem, "name swap: too long");
                return None;
            }
        }
        Some(stem + ext)
    }
}

impl Rule {
    fn of(rule: &str) -> Option<Self> {
        let parts: Vec<&str> = rule.split(':').collect();
        let pattern = parts[0];
        let count = match parts.get(2).copied().unwrap_or("0") {
            "" => 0,
            count => count.trim().parse::<usize>().ok()?,
        };
        let flags = match parts.get(3).copied().unwrap_or("NOFLAG").to_uppercase().as_str() {
            "I" | "IGNORECASE" => "(?i)",
            "M" | "MULTILINE" => "(?m)",
            "S" | "DOTALL" => "(?s)",
            "X" | "VERBOSE" => "(?x)",
            _ => "",
        };
        let regex = RegexBuilder::new(&format!("{flags}{pattern}"))
            .backtrack_limit(BACKTRACK_LIMIT)
            .build()
            .inspect_err(|error| warn!(%error, pattern, "name swap pattern"))
            .ok()?;
        Some(Self { regex, replacement: parts.get(1).copied().unwrap_or_default().to_owned(), count })
    }
}

pub(crate) fn bad_rule(rules: &str) -> Option<&str> {
    let works = |rule: &str| {
        let found = Regex::new("").ok().and_then(|any| any.captures("").ok().flatten());
        let expands = |rule: Rule| found.is_some_and(|f| expand(&f, &rule.replacement, &mut String::new()).is_some());
        Rule::of(rule).is_some_and(expands)
    };
    rules.split('|').find(|rule| !works(rule))
}

fn split_ext(name: &str) -> (&str, &str) {
    let leading = name.len() - name.trim_start_matches('.').len();
    match name[leading..].rfind('.') {
        Some(dot) => name.split_at(leading + dot),
        None => (name, ""),
    }
}

fn expand(found: &Captures<'_, str>, template: &str, out: &mut String) -> Option<()> {
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next()? {
            'g' if chars.peek() == Some(&'<') => {
                chars.next();
                let group: String = chars.by_ref().take_while(|c| *c != '>').collect();
                let text = match group.parse::<usize>() {
                    Ok(n) => found.get(n),
                    Err(_) => found.name(&group),
                };
                out.push_str(text.map_or("", |m| m.as_str()));
            }
            d @ '0'..='9' => {
                let mut number = d.to_string();
                if let Some(second) = chars.next_if(char::is_ascii_digit) {
                    number.push(second);
                }
                out.push_str(found.get(number.parse().ok()?).map_or("", |m| m.as_str()));
            }
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            '\\' => out.push('\\'),
            letter if letter.is_ascii_alphabetic() => return None,
            other => {
                out.push('\\');
                out.push(other);
            }
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use rmlx_testkit::Env;
    use rmlx_types::{
        Destination, EngineHint, FileEntry, FileKind, FileSet, OptionValue, Origin, Settings, Source, Step,
        TaskOptions, TaskSpec, TaskView, UserId,
    };

    use super::{Names, Rules, Swap, bad_rule, split_ext, untagged};

    struct NoSettings;

    impl Settings for NoSettings {
        fn get(&self, _: &str) -> Option<OptionValue> {
            None
        }
    }

    fn task(rules: &str) -> TaskSpec {
        TaskSpec {
            owner: UserId(1),
            origin: Origin::Api { token: 1 },
            source: Source::Magnet("m".into()),
            engine: EngineHint::Auto,
            opts: TaskOptions { name_swap: Some(rules.into()), ..TaskOptions::default() },
            dest: Destination::Mega,
        }
    }

    async fn swapped(names: &[&str], rules: &str) -> Vec<String> {
        let env = Env::start().await.unwrap();
        let ctx = env.ctx();
        let task = task(rules);
        let mut files = Vec::new();
        for name in names {
            std::fs::write(ctx.folder.join(name), name).unwrap();
            files.push(FileEntry::new(name, 1, FileKind::Other));
        }
        let view = TaskView { spec: &task, settings: &NoSettings };
        let done = Swap.run(view, &ctx, FileSet::from(files)).await.unwrap();
        for (file, name) in done.files.iter().zip(names) {
            assert_eq!(std::fs::read_to_string(ctx.folder.join(&file.path)).unwrap(), *name);
        }
        done.files.iter().map(|f| f.path.to_str().unwrap().to_owned()).collect()
    }

    #[tokio::test]
    async fn a_rule_never_moves_a_file_out_of_its_folder_or_over_another() {
        for rules in ["evil:../../config", "evil:/config", "evil:..\\\\config", "evil:sub/config", "evil:C:\\\\config"]
        {
            assert_eq!(swapped(&["evil.toml"], rules).await, ["evil.toml"], "{rules}");
        }
        assert_eq!(swapped(&["Ep 01.mkv", "Ep 02.mkv"], " \\d+:").await, ["Ep.mkv", "Ep 02.mkv"]);
        assert_eq!(swapped(&["dune.mkv"], "dune:Dune").await, ["Dune.mkv"]);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_name_differing_only_in_case_is_another_file() {
        assert_eq!(swapped(&["dune.mkv", "Dune.mkv"], "dune:Dune").await, ["dune.mkv", "Dune.mkv"]);
    }

    #[tokio::test]
    async fn a_slow_rule_leaves_the_runtime_free() {
        let env = Env::start().await.unwrap();
        let (ctx, task) = (env.ctx(), task("(a+)+\\1b:x"));
        let files = FileSet::from(vec![FileEntry::new("aaaaaaaaaaaaaaaaaaaaaaaa!.mkv", 1, FileKind::Other)]);
        let run = Swap.run(TaskView { spec: &task, settings: &NoSettings }, &ctx, files);
        assert!(futures_util::FutureExt::now_or_never(run).is_none(), "matched on the runtime's thread");
    }

    #[test]
    fn a_mirror_gets_its_rules_then_a_plain_prefix_and_suffix_once() {
        let names = Names { rules: "x:y".into(), prefix: untagged("<b>@me</b>\\s"), suffix: "-hd".into() };
        assert_eq!(names.all(&["x.tar.gz".into()]), [Some("@me y.tar-hd.gz".into())]);
        assert_eq!(names.all(&["@me x.mkv".into()]), [Some("@me y-hd.mkv".into())]);
        assert_eq!(names.all(&["a".repeat(250)]), [None], "too long");
        assert_eq!(untagged("a<b"), "a<b");
    }

    #[test]
    fn the_rule_that_cannot_work_is_named() {
        for rules in ["", "old:new|www.site.com:", "(\\w+)-(\\w+):\\2-\\1", "a:b:1:I"] {
            assert_eq!(bad_rule(rules), None, "{rules}");
        }
        for (rules, bad) in [("a:b|(x:y", "(x:y"), ("a:b:many", "a:b:many"), ("a:\\d", "a:\\d")] {
            assert_eq!(bad_rule(rules), Some(bad), "{rules}");
        }
    }

    #[test]
    fn rules_apply_to_the_stem_as_python_applies_them() {
        let swap = |name: &str, rules: &str| Rules::of(rules)?.swap(name);
        let cases = [
            ("www.site.com Dune.2021.mkv", "\\.:_", " Dune_2021.mkv"),
            ("a-b-c.txt", "-:+:1", "a+b-c.txt"),
            ("Hello World.mp4", "hello:Bye:0:I", "Bye World.mp4"),
            ("Hello World.mp4", "hello:Bye", "Hello World.mp4"),
            ("left-right.srt", "(\\w+)-(\\w+):\\2-\\1", "right-left.srt"),
            ("left-right.srt", "(\\w+)-(\\w+):\\g<2>_\\g<1>", "right_left.srt"),
            ("xy.zip", "(?<=x)y:Z", "xZ.zip"),
            ("a b.mkv", "a: A | b:B", " A B.mkv"),
            ("name.mkv", "(:x", "name.mkv"),
            ("name.mkv", "e:x:many", "name.mkv"),
        ];
        for (name, rules, want) in cases {
            assert_eq!(swap(name, rules).unwrap_or_else(|| name.into()), want, "{name} with {rules}");
        }
        assert_eq!(swap("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa!.mkv", "(a+)+\\1b:x"), None, "catastrophic");
        assert_eq!(swap("a.mkv", &format!("a:{}", "b".repeat(300))), None, "too long");
        assert_eq!(split_ext(".bashrc"), (".bashrc", ""));
        assert_eq!(split_ext("a.tar.gz"), ("a.tar", ".gz"));
    }
}
