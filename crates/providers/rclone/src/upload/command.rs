//! Where an upload goes and its `rclone` command. `place`: the destination and whether the bot's config may be opened;
//! `under`: path containment; `args`: never `-L`; `follows_links`: detects link-following flags to drop.

use std::path::Path;

use rmlx_types::{Destination, OptionValue, Role, Settings, TaskError};

use crate::config::{OWN, Target};
use crate::flags;

const DRIVE: [&str; 6] = ["--tpslimit", "1", "--tpslimit-burst", "1", "--transfers", "1"];

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub target: Target,
    pub owner_cloud: bool,
}

pub(crate) fn place(
    dest: &Destination,
    role: Role,
    settings: &dyn Settings,
    bot: &dyn Settings,
) -> Result<Place, TaskError> {
    let text = |settings: &dyn Settings, key| match settings.get(key) {
        Some(OptionValue::Str(value)) => value.trim().trim_matches('/').to_owned(),
        _ => String::new(),
    };
    let (path, checked) = match dest {
        Destination::Rclone { path: Some(path) } => (path.trim_matches('/').to_owned(), true),
        _ => {
            let path = text(settings, "RCLONE_PATH");
            let tokens = settings.get("USER_TOKENS") == Some(OptionValue::Bool(true));
            let path = if tokens && !path.is_empty() && !path.starts_with(OWN) { format!("{OWN}{path}") } else { path };
            let checked = under(&path, &text(bot, "RCLONE_PATH"));
            (path, checked)
        }
    };
    if path.is_empty() {
        return Err(TaskError::failed("ul_rclone.no_destination", "no RCLONE_PATH"));
    }
    let target = Target::parse(&path)
        .ok_or_else(|| TaskError::with_args("ul_rclone.bad_destination", &[("path", &path)], "no remote:path"))?;
    Ok(Place { target, owner_cloud: role >= Role::Sudo || checked })
}

fn under(path: &str, root: &str) -> bool {
    !root.is_empty()
        && path.strip_prefix(root).is_some_and(|rest| {
            (rest.is_empty() || rest.starts_with('/') || root.ends_with(':'))
                && !rest.split('/').any(|part| part == "..")
        })
}

#[must_use]
pub(super) fn args(
    settings: &dyn Settings,
    method: &str,
    config: &Path,
    source: &str,
    dest: &str,
    flags: &str,
    drive: bool,
) -> Vec<String> {
    let mut args = flags::transfer(method, config, source, dest, settings);
    args.extend(flags::parse(flags).into_iter().filter(|flag| !follows_links(flag)));
    if drive && flags.is_empty() {
        args.extend(DRIVE.map(str::to_owned));
    }
    args
}

pub(crate) fn follows_links(flag: &str) -> bool {
    let name = flag.split('=').next().unwrap_or(flag);
    name == "--copy-links" || (!name.starts_with("--") && name.starts_with('-') && name.contains('L'))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use rmlx_types::{Destination, OptionValue, Role, Settings, TaskError};

    use super::{Place, args, place};
    use crate::config::Target;

    struct With(Vec<(&'static str, OptionValue)>);

    impl Settings for With {
        fn get(&self, key: &str) -> Option<OptionValue> {
            self.0.iter().find(|(k, _)| *k == key).map(|(_, v)| v.clone())
        }
    }

    fn path(path: &str) -> With {
        With(vec![("RCLONE_PATH", OptionValue::Str(path.into()))])
    }

    #[test]
    fn an_upload_never_follows_links_and_throttles_drive_only_without_flags() {
        let conf = Path::new("c.conf");
        let drive = args(&With(vec![]), "move", conf, "./show", "gd:m/show", "", true).join(" ");
        assert_eq!(
            drive,
            "move --fast-list --config c.conf -P ./show gd:m/show --retries-sleep 3s --ignore-case \
             --low-level-retries 1 -M --exclude *.{aria2,!qB} --tpslimit 1 --tpslimit-burst 1 --transfers 1"
        );
        let flagged = args(&With(vec![]), "copy", conf, "./a", "gd:", "--transfers:4|--checksum", true);
        assert_eq!(flagged[0], "copy");
        assert_eq!(flagged[flagged.len() - 2..], ["--transfers=4", "--checksum"]);
        let s3 = args(&With(vec![]), "move", conf, "./a", "s3:b", "", false);
        assert!(!s3.iter().any(|a| a == "-L" || a.starts_with("--tpslimit")));
        let linked = args(&With(vec![]), "copy", conf, "./a", "s3:b", "-L|--copy-links:true|-PL|--checksum", false);
        assert_eq!(linked[linked.len() - 1], "--checksum");
        assert!(!linked.iter().any(|a| a.contains('L') || a.contains("copy-links")));
    }

    #[test]
    fn a_user_opens_the_bots_config_only_under_the_bots_rclone_path() {
        let dest = |path: Option<&str>| Destination::Rclone { path: path.map(Into::into) };
        let bot = path("gd:Mirrors/");
        let allowed = |role: Role, dest: &Destination, user: &With| place(dest, role, user, &bot).unwrap().owner_cloud;

        assert!(allowed(Role::User, &dest(None), &path("gd:Mirrors")));
        assert!(allowed(Role::User, &dest(None), &path("gd:Mirrors/sub")));
        assert!(!allowed(Role::User, &dest(None), &path("gd:Mirrors2")));
        assert!(!allowed(Role::User, &dest(None), &path("other:x")));
        assert!(allowed(Role::Sudo, &dest(None), &path("other:x")));
        assert!(allowed(Role::User, &dest(Some("other:x")), &path("")), "checked at submit");

        let tokens =
            With(vec![("RCLONE_PATH", OptionValue::Str("mine:x".into())), ("USER_TOKENS", OptionValue::Bool(true))]);
        let own = Target { own: true, remote: "mine".into(), path: "x".into() };
        assert_eq!(place(&dest(None), Role::User, &tokens, &bot).unwrap(), Place { target: own, owner_cloud: false });

        let key = |user: &With| match place(&dest(None), Role::Owner, user, &bot) {
            Err(TaskError::Failed { key, .. }) => key,
            other => panic!("{other:?}"),
        };
        assert_eq!(key(&path("")), "ul_rclone.no_destination");
        assert_eq!(key(&path("nocolon")), "ul_rclone.bad_destination");
    }
}
