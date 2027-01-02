//! Google Drive categories for `-gc` and the picker: Root from `GDRIVE_ID`, the owner's `categories.txt`, then the
//! user's `DRIVE_CAT` when enabled. `file`, `own`: parse each source; `all`: merged, later names replacing earlier.

use rmlx_types::{OptionValue, Settings};

pub const FILE: &str = "categories.txt";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Category {
    pub name: String,
    pub drive_id: String,
    pub index: String,
}

#[must_use]
pub fn file(text: &str) -> Vec<Category> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            let with_index = line.split_whitespace().last()?.starts_with("http");
            let mut words = line.rsplitn(if with_index { 3 } else { 2 }, char::is_whitespace);
            let index = if with_index { words.next()?.to_owned() } else { String::new() };
            let drive_id = words.next()?.to_owned();
            let name = words.next()?.trim().to_owned();
            Some(Category { name, drive_id, index })
        })
        .collect()
}

fn own(text: &str) -> Vec<Category> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split('|').map(str::trim);
            let (name, drive_id) = (parts.next()?, parts.next()?);
            let index = parts.next().unwrap_or_default();
            (!name.is_empty() && !drive_id.is_empty()).then(|| Category {
                name: name.into(),
                drive_id: drive_id.into(),
                index: index.into(),
            })
        })
        .collect()
}

#[must_use]
pub fn all(bot: &dyn Settings, user: &dyn Settings, file_text: Option<&str>) -> Vec<Category> {
    let text = |settings: &dyn Settings, key| match settings.get(key) {
        Some(OptionValue::Str(value)) => value.trim().to_owned(),
        _ => String::new(),
    };
    let on = |settings: &dyn Settings, key| matches!(settings.get(key), Some(OptionValue::Bool(true)));
    let mut all = Vec::<Category>::new();
    let root = text(bot, "GDRIVE_ID");
    if !root.is_empty() {
        all.push(Category { name: "Root".into(), drive_id: root, index: text(bot, "INDEX_URL") });
    }
    all.extend(file_text.map(file).unwrap_or_default());
    if on(bot, "DRIVE_CATEGORY_MODE") && on(user, "DRIVE_CAT_MODE") {
        all.extend(own(&text(user, "DRIVE_CAT")));
    }
    let mut kept: Vec<Category> = Vec::new();
    for category in all {
        match kept.iter_mut().find(|k| k.name == category.name) {
            Some(old) => *old = category,
            None => kept.push(category),
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::{Category, file};

    #[test]
    fn a_categories_line_may_have_an_index_and_a_name_with_spaces() {
        let cat = |name: &str, drive_id: &str, index: &str| Category {
            name: name.into(),
            drive_id: drive_id.into(),
            index: index.into(),
        };
        let text = "Movies 0AbCdEfGhIjKlMnOpQr https://idx.example/0:\nTV Shows 1AbCdEf\n\nlonely\n";
        assert_eq!(
            file(text),
            [cat("Movies", "0AbCdEfGhIjKlMnOpQr", "https://idx.example/0:"), cat("TV Shows", "1AbCdEf", "")]
        );
    }
}
