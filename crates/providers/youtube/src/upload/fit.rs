//! Bounds text to what YouTube takes, keeping `<`, `>` and control characters from the API. `title`: at most 100
//! characters; `description`: at most 5000 bytes; `tags`: cleaned, at most 500 characters; `strip`: the cleaning.

pub(crate) fn title(name: &str) -> String {
    let title = strip(name).trim().chars().take(100).collect::<String>();
    if title.is_empty() { "Untitled".to_owned() } else { title }
}

pub(crate) fn description(text: &str) -> String {
    const LIMIT: usize = 5000;
    let cut = strip(text);
    if cut.len() <= LIMIT {
        return cut;
    }
    let mut end = LIMIT;
    while !cut.is_char_boundary(end) {
        end -= 1;
    }
    cut[..end].to_owned()
}

pub(crate) fn tags(list: &[String]) -> Vec<String> {
    let mut tags = Vec::new();
    let mut left = 500usize;
    for tag in list {
        let cut = strip(tag).replace(',', "");
        if cut.is_empty() {
            continue;
        }
        let len = cut.chars().count();
        if len > left {
            break;
        }
        left -= len;
        tags.push(cut);
    }
    tags
}

fn strip(text: &str) -> String {
    text.chars().filter(|c| !c.is_control() && !matches!(c, '<' | '>')).collect()
}
