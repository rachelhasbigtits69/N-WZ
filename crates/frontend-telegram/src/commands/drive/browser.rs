//! The folder browser for `/gdclean`, reused by the `gdl` and `rcl` pickers. `Browser`: server-side position, listing
//! and page; `listed`, `open`, `back`, `root`, `restart`: move between folders; `landed`, `page_left`, `page_right`:
//! paging that wraps and clamps; `pick_page`, `item_rows`, `entry_label`, `header`, `footer`: render the page and
//! buttons; a `+N` button sets how many pages an arrow moves; buttons carry listing indexes, never ids.

use std::time::{Duration, SystemTime};

use rmlx_types::Entry;

use crate::ui::card::facts;
use crate::ui::format::{size, time};
pub(crate) use crate::ui::menu::button;
use crate::ui::render::{Button, Rendered, Tr};

pub(crate) const PAGE: usize = 6;

pub(crate) const PICK_STEPS: [usize; 8] = [1, 2, 4, 6, 10, 30, 50, 100];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Parent {
    pub(crate) id: String,
    pub(crate) name: String,
}

#[derive(Debug)]
pub(crate) struct PickPage {
    pub(crate) upload: bool,
    pub(crate) default: Option<String>,
    pub(crate) middle: Rendered,
    pub(crate) area: &'static str,
    pub(crate) footer: Vec<Button>,
}

#[derive(Debug, Clone)]
pub(crate) struct Browser {
    start: String,
    pub(crate) id: String,
    pub(crate) items: Vec<Entry>,
    pub(crate) parents: Vec<Parent>,
    pub(crate) iter_start: usize,
    pub(crate) page_step: usize,
    opened: SystemTime,
    life: Duration,
}

impl Browser {
    pub(crate) fn new(start: &str, life: Duration, opened: SystemTime) -> Self {
        Self {
            start: start.to_owned(),
            id: start.to_owned(),
            items: Vec::new(),
            parents: vec![Parent { id: start.to_owned(), name: "root".to_owned() }],
            iter_start: 0,
            page_step: 1,
            opened,
            life,
        }
    }

    pub(crate) fn listed(&mut self, id: &str, items: Vec<Entry>) {
        self.id = id.to_owned();
        self.items = items;
        self.iter_start = 0;
    }

    fn landed(&self, start: i64) -> usize {
        let (n, page) = (self.items.len() as i64, PAGE as i64);
        if n <= start {
            return 0;
        }
        if start < 0 {
            return (page * ((n + page - 1) / page - 1)).max(0) as usize;
        }
        start as usize
    }

    pub(crate) fn page(&self) -> (usize, usize) {
        let pages = self.items.len().div_ceil(PAGE);
        let page = if self.iter_start == 0 { 1 } else { self.iter_start / PAGE + 1 };
        (page, pages)
    }

    pub(crate) fn page_left(&mut self) {
        let step = PAGE as i64 * self.page_step as i64;
        self.iter_start = self.landed(self.iter_start as i64 - step);
    }

    pub(crate) fn page_right(&mut self) {
        let step = PAGE as i64 * self.page_step as i64;
        self.iter_start = self.landed(self.iter_start as i64 + step);
    }

    pub(crate) fn open(&mut self, entry: &Entry) {
        self.parents.push(Parent { id: entry.id.clone(), name: entry.name.clone() });
    }

    pub(crate) fn back(&mut self) -> String {
        self.parents.pop();
        match self.parents.last() {
            Some(parent) => parent.id.clone(),
            None => self.prefix(),
        }
    }

    pub(crate) fn root(&mut self) -> String {
        let Some(first) = self.parents.first().cloned() else { return self.prefix() };
        self.parents.truncate(1);
        first.id
    }

    pub(crate) fn restart(&mut self, start: &str, name: &str) {
        self.start = start.to_owned();
        self.id = start.to_owned();
        self.items.clear();
        self.iter_start = 0;
        self.parents = vec![Parent { id: start.to_owned(), name: name.to_owned() }];
    }

    pub(crate) fn pick_page(&self, tr: &Tr, page: PickPage, now: SystemTime) -> Rendered {
        let t = |k: &str| tr.get(&format!("tg_drive.pick.{k}"), &[]);
        let items = tr.get("tg_drive.pick.items", &[("n", &self.items.len().to_string())]);
        let (page_no, pages) = self.page();
        let numbers = [("page", page_no.to_string()), ("pages", pages.to_string())];
        let numbers = numbers.each_ref().map(|(name, n)| (*name, n.as_str()));
        let pages = if self.paged() { tr.get("tg_drive.pick.page_line", &numbers) } else { String::new() };
        let closes = tr.get("tg_drive.pick.closes", &[("time", &self.remaining(now))]);
        let mut rendered = Rendered::title(t("choose_path"))
            .about(t(if page.upload { "upload" } else { "download" }))
            .note(facts([items, pages, closes]));
        if let Some(default) = page.default {
            rendered = rendered.note(default);
        }
        rendered = rendered.plain(page.middle);
        row(&mut rendered, self.pick_header(page.area));
        for one in self.item_rows(page.area) {
            row(&mut rendered, one);
        }
        for two in page.footer.chunks(2) {
            row(&mut rendered, two.to_vec());
        }
        rendered
    }

    pub(crate) fn item_rows(&self, area: &str) -> Vec<Vec<Button>> {
        let start = self.iter_start;
        self.items[start..(start + PAGE).min(self.items.len())]
            .iter()
            .enumerate()
            .filter_map(|(at, entry)| {
                let args = format!("{} {}", if entry.folder { "fo" } else { "fi" }, start + at);
                Some(vec![button(entry_label(entry), area, "pa", &args)?])
            })
            .collect()
    }

    fn prefix(&self) -> String {
        let rest = ["mtp:", "tp:", "sa:"].iter().find_map(|p| self.start.strip_prefix(p)).unwrap_or(&self.start);
        self.start[..self.start.len() - rest.len()].to_owned()
    }

    pub(crate) fn path(&self) -> String {
        self.parents.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join("/")
    }

    pub(crate) fn remaining(&self, now: SystemTime) -> String {
        let gone = now.duration_since(self.opened).unwrap_or_default();
        time(self.life.saturating_sub(gone).as_secs())
    }

    fn paged(&self) -> bool {
        self.items.len() > PAGE
    }

    pub(crate) fn header(&self, area: &str) -> Vec<Button> {
        self.steps_row(area, &[1, 2, 4, 6, 10])
    }

    pub(crate) fn pick_header(&self, area: &str) -> Vec<Button> {
        self.steps_row(area, &PICK_STEPS)
    }

    fn steps_row(&self, area: &str, steps: &[usize]) -> Vec<Button> {
        let pages = self.page().1;
        if pages < 4 {
            return Vec::new();
        }
        steps
            .iter()
            .filter(|step| **step < pages)
            .filter_map(|step| {
                Some(button(format!("+{step}"), area, "ps", &step.to_string())?.chosen(*step == self.page_step))
            })
            .collect()
    }

    fn pages_row(&self, area: &str) -> Vec<Button> {
        if !self.paged() {
            return Vec::new();
        }
        let (page, pages) = self.page();
        let here = button(format!("{page}/{pages}"), area, "ps", &self.page_step.to_string());
        [button("←".into(), area, "pre", ""), here, button("→".into(), area, "nex", "")].into_iter().flatten().collect()
    }

    pub(crate) fn footer(&self, tr: &Tr, area: &str) -> [Vec<Button>; 2] {
        let mut up = Vec::new();
        if self.parents.len() > 1 {
            up.extend(button(tr.get("menu.back", &[]), area, "back", ""));
            up.extend(button(tr.get("tg_drive.clean.back_to_root", &[]), area, "root", ""));
        }
        [self.pages_row(area), up]
    }
}

pub(crate) fn entry_label(entry: &Entry) -> String {
    if entry.folder {
        format!("› {}", entry.name)
    } else {
        facts([entry.size.map(size).unwrap_or_default(), entry.name.clone()])
    }
}

pub(crate) fn row(rendered: &mut Rendered, buttons: Vec<Button>) {
    if !buttons.is_empty() {
        *rendered = std::mem::take(rendered).row(buttons);
    }
}
