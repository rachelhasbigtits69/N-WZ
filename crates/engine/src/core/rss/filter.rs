//! Filters feed items by a subscription's include and exclude lists. `accepts`: every include group must match and no
//! exclude term, optionally ignoring case.

pub fn accepts(include: &[Vec<String>], exclude: &[Vec<String>], sensitive: bool, title: &str) -> bool {
    if !sensitive {
        return include.iter().all(|group| group.iter().any(|term| title.contains(term)))
            && exclude.iter().all(|group| !group.iter().any(|term| title.contains(term)));
    }
    let title = title.to_lowercase();
    let hit = |group: &Vec<String>| group.iter().any(|term| title.contains(&term.to_lowercase()));
    include.iter().all(hit) && exclude.iter().all(|group| !hit(group))
}

#[cfg(test)]
mod tests {
    use super::accepts;

    fn lists(lists: &[&[&str]]) -> Vec<Vec<String>> {
        lists.iter().map(|g| g.iter().map(|t| (*t).to_owned()).collect()).collect()
    }

    #[test]
    fn every_include_group_must_hit_and_no_exclude_may() {
        let include = lists(&[&["1080"], &["mkv"]]);
        assert!(accepts(&include, &[], false, "Show 1080 mkv"));
        assert!(!accepts(&include, &[], false, "Show 720p mkv"));
        assert!(!accepts(&include, &lists(&[&["flv"]]), false, "Show 1080 mkv flv"));
    }

    #[test]
    fn or_terms_within_one_group() {
        let include = lists(&[&["1080", "720"], &["mkv"]]);
        assert!(accepts(&include, &[], false, "720 mkv"));
        assert!(!accepts(&include, &[], false, "1080 mp4"));
    }

    #[test]
    fn sensitive_ignores_case() {
        let include = lists(&[&["MKV"]]);
        assert!(accepts(&include, &[], true, "show.mkv"));
        assert!(!accepts(&include, &[], false, "show.mkv"));
    }

    #[test]
    fn an_empty_term_matches_everything() {
        assert!(accepts(&[vec![String::new()]], &[], false, "any title"));
    }
}
