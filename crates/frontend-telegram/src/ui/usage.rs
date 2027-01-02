//! The card a task command answers with, and the pages behind it. `Usage`: which options a command has, by group;
//! `of`: by the command as typed, which the examples then name; `card`: one example, its short forms, the popular options and more examples; `options`: the
//! popular options and a button per group; `group`: one group's options; `flag`: one option in full; `examples`:
//! commands to copy; `open`: the page a button names; `send_usage`: answers a command without a link.

use crate::client::transport::Message;
use crate::dispatch::callback::Menu;
use crate::dispatch::handler::{COMMANDS, Ctx, HandlerError};
use crate::settings::suffix;
use crate::ui::menu::{MENU_LIFE, button, close_button, grid};
use crate::ui::render::{Button, ButtonStyle, Rendered, Tr};

type Groups = &'static [(&'static str, &'static [&'static str])];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Usage {
    Mirror,
    Yt,
    Clone,
}

const VIDEO: &[&str] = &["convert_media", "screenshot", "sample_video", "metadata", "ffmpeg_cmds"];
const TELEGRAM: &[&str] = &["leech_as", "thumb", "split_size", "thumbnail_layout", "transmission"];
const PLACE: &[&str] = &["upload", "force_start", "rcf"];
const MANY: &[&str] = &["multi_link", "bulk", "same_dir"];

const MIRROR: Groups = &[
    ("names", &["new_name", "extract_zip", "join", "name_swap"]),
    ("torrents", &["select_files", "seed", "stream", "seedr_arg"]),
    ("many", MANY),
    ("place", PLACE),
    ("video", VIDEO),
    ("telegram", TELEGRAM),
    ("links", &["tg_links", "rclone_dl", "dl_auth", "headers", "user_download", "alldebrid_arg", "real_debrid_arg"]),
];
const YT: Groups = &[
    ("quality", &["qual", "yt_opt"]),
    ("names", &["yt_new_name", "zip_arg", "name_swap"]),
    ("many", MANY),
    ("place", PLACE),
    ("video", VIDEO),
    ("telegram", TELEGRAM),
];
const CLONE: Groups = &[("all", &["gdrive", "rclone_cl", "tg_clone", "multi_link", "bulk"])];

impl Usage {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Mirror => "mirror",
            Self::Yt => "yt",
            Self::Clone => "clone",
        }
    }

    pub(crate) fn of(command: &str) -> Self {
        match command {
            "ytdl" | "y" | "ytdlleech" | "yl" | "ytdlzip" | "yz" | "ytdlzipleech" | "yzl" => Self::Yt,
            "clone" | "cl" => Self::Clone,
            _ => Self::Mirror,
        }
    }

    pub(crate) const fn groups(self) -> Groups {
        match self {
            Self::Mirror => MIRROR,
            Self::Yt => YT,
            Self::Clone => CLONE,
        }
    }

    pub(crate) fn flags(self) -> impl Iterator<Item = (usize, &'static str)> {
        self.groups().iter().enumerate().flat_map(|(group, (_, flags))| flags.iter().map(move |flag| (group, *flag)))
    }

    const fn popular(self) -> &'static [&'static str] {
        match self {
            Self::Mirror => &["new_name", "extract_zip", "select_files", "upload"],
            Self::Yt => &["qual", "yt_new_name", "upload"],
            Self::Clone => &[],
        }
    }
}

struct Page<'a> {
    tr: &'a Tr,
    name: &'a str,
    typed: String,
    usage: Usage,
}

impl Page<'_> {
    fn say(&self, key: &str) -> String {
        self.tr.get(&format!("help.{key}"), &[]).replace("/cmd", &self.typed)
    }

    fn button(&self, text: String, action: &str, number: Option<usize>) -> Option<Button> {
        let args = number.map_or_else(|| self.name.to_owned(), |n| format!("{}:{n}", self.name));
        button(text, "help", action, &args)
    }

    fn back(&self, action: &str, number: Option<usize>) -> impl Iterator<Item = Button> {
        let back = self.button(self.tr.get("menu.back", &[]), action, number);
        back.into_iter().chain(close_button(self.tr, "help"))
    }

    fn rows(&self, r: Rendered, flags: &[&str]) -> Rendered {
        r.fields(flags.iter().map(|f| (self.say(&format!("flag.{f}.use")), self.say(&format!("flag.{f}.about")))))
    }

    fn title(&self) -> Rendered {
        Rendered::title(self.say("title")).about(self.typed.as_str())
    }

    fn card(&self) -> Rendered {
        let known = COMMANDS.iter().find(|c| c.names.contains(&self.name)).map_or(&[][..], |c| c.names);
        let example = match known.first().copied().unwrap_or_default() {
            c if c.starts_with("qb") => "torrent",
            c if c.starts_with("nzb") => "nzb",
            _ => self.usage.name(),
        };
        let code = |text: String| Rendered::new().code(text);
        let suffix = self.typed.strip_prefix(&format!("/{}", self.name)).unwrap_or_default();
        let short = known.iter().filter(|name| **name != self.name).map(|name| format!("/{name}{suffix}"));
        let short = Some(short.collect::<Vec<_>>().join(" ")).filter(|short| !short.is_empty());
        let rows = short.map(|short| (self.say("also"), code(short)));
        let rows = rows.into_iter().chain([(self.say("or"), self.say(&format!("usage.{}", self.usage.name())).into())]);
        let popular = match self.usage.popular() {
            [] => self.usage.groups()[0].1,
            popular => popular,
        };
        let r = self.title().example(self.say(&format!("example.{example}"))).rows(rows);
        let r = self.rows(r.plain("\n").bold(self.say("options")), popular);
        let r = r.plain("\n").bold(self.say("examples")).plain("\n").blockquote(self.examples(), true);
        let more = self.button(self.say("more_options"), "opts", None).map(|b| b.styled(ButtonStyle::Primary));
        let all = button(self.say("all"), "help", "guide", "home");
        r.row(more).row(all.into_iter().chain(close_button(self.tr, "help")))
    }

    fn options(&self) -> Rendered {
        if self.usage.groups().len() == 1 {
            return self.group(0).unwrap_or_default();
        }
        let r = self.title().about(self.say("options"));
        let groups = self.usage.groups().iter().enumerate();
        let groups =
            groups.filter_map(|(n, (group, _))| self.button(self.say(&format!("group.{group}")), "grp", Some(n)));
        grid(self.rows(r, self.usage.popular()), groups.collect(), 2).row(self.back("use", None))
    }

    fn group(&self, number: usize) -> Option<Rendered> {
        let (group, flags) = self.usage.groups().get(number)?;
        let r = self.title().about(self.say(&format!("group.{group}")));
        let all = self.usage.flags().enumerate().filter(|(_, (group, _))| *group == number);
        let buttons = all.filter_map(|(n, (_, f))| self.button(self.say(&format!("flag.{f}.button")), "flag", Some(n)));
        let back = if self.usage.groups().len() == 1 { "use" } else { "opts" };
        Some(grid(self.rows(r, flags), buttons.collect(), 2).row(self.back(back, None)))
    }

    fn flag(&self, number: usize) -> Option<Rendered> {
        let (group, flag) = self.usage.flags().nth(number)?;
        let say = |part: &str| self.say(&format!("flag.{flag}.{part}"));
        let r = Rendered::title(say("button")).about(Rendered::new().code(say("use"))).note(say("about"));
        let r = r.example(say("example"));
        let more = say("more");
        let r = if more.is_empty() { r } else { r.plain("\n").blockquote(more, true) };
        Some(r.row(self.back("grp", Some(group))))
    }

    fn examples(&self) -> Rendered {
        let text = self.say(&format!("examples_of.{}", self.usage.name()));
        let mut lines = text.lines();
        let mut r = Rendered::new();
        while let (Some(what), Some(command)) = (lines.next(), lines.next()) {
            let gap = if r.pieces().is_empty() { "" } else { "\n" };
            r = r.plain(gap).bold(what).plain("\n").code(command);
        }
        r
    }
}

pub(crate) fn open(tr: &Tr, suffix: &str, action: &str, args: &str) -> Option<Rendered> {
    let (name, number) = args.split_once(':').unwrap_or((args, "0"));
    let name = COMMANDS.iter().flat_map(|c| c.names).find(|known| **known == name)?;
    let page = Page { tr, name, typed: format!("/{name}{suffix}"), usage: Usage::of(name) };
    let number = number.parse().ok()?;
    match action {
        "use" => Some(page.card()),
        "opts" => Some(page.options()),
        "grp" => page.group(number),
        "flag" => page.flag(number),
        _ => None,
    }
}

pub async fn send_usage(ctx: &Ctx, to: &Message, tr: &Tr, command: &str) -> Result<(), HandlerError> {
    let card = open(tr, &suffix(ctx), "use", command).unwrap_or_default();
    let at = ctx.reply(to, &card).await?;
    ctx.menus.open(at.chat.chat, at.id, Menu { area: "help", owner: None, expires: ctx.clock.now() + MENU_LIFE });
    Ok(())
}
