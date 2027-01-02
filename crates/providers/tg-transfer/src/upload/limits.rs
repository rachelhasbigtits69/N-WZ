//! Which client sends a file and how much one message may carry. `mode`: flags else `TRANSMISSION_MODE`; `part_limit`:
//! the user session's limit, else 2000 MiB; `via`: user session in user mode or above 2000 MiB, else the bot.

use rmlx_types::{BOT_PART_LIMIT, Destination, OptionValue, Settings, Transmission, UploadJob, excepted};

use super::send::Via;

pub(crate) fn mode(job: &UploadJob, settings: &dyn Settings) -> Transmission {
    let mode = job.opts.transmission.unwrap_or_else(|| match settings.get("TRANSMISSION_MODE") {
        Some(OptionValue::Str(mode)) if mode == "bot" => Transmission::Bot,
        Some(OptionValue::Str(mode)) if mode == "user" => Transmission::User,
        _ => Transmission::Hybrid,
    });
    let dump = matches!(job.dest, Destination::Telegram { chat: Some(_), .. })
        || !job.origin.telegram().is_some_and(|(chat, _)| excepted(settings, chat.chat))
            && matches!(settings.get("LEECH_LOG_CHAT"), Some(OptionValue::Str(chat)) if !chat.is_empty());
    let channel = job.origin.telegram().is_some_and(|(chat, _)| chat.chat < -1_000_000_000_000);
    if dump || channel { mode } else { Transmission::Bot }
}

pub(crate) fn part_limit(mode: Transmission, session: Option<u64>) -> u64 {
    session.filter(|_| mode != Transmission::Bot).unwrap_or(BOT_PART_LIMIT)
}

pub(crate) fn via(mode: Transmission, size: u64, session: bool) -> Via {
    if session && (mode == Transmission::User || size > BOT_PART_LIMIT) { Via::User } else { Via::Bot }
}

#[cfg(test)]
mod tests {
    use rmlx_telegram::pool::{PREMIUM_SPLIT, SPLIT};
    use rmlx_types::{ChatRef, Destination, FileSet, OptionValue, Settings, TgTarget, Transmission, UploadJob};

    use super::{BOT_PART_LIMIT, Via, mode, part_limit, via};

    struct Hybrid;

    impl Settings for Hybrid {
        fn get(&self, key: &str) -> Option<OptionValue> {
            (key == "TRANSMISSION_MODE").then(|| OptionValue::Str("both".into()))
        }
    }

    #[test]
    fn the_part_limit_follows_the_client_that_sends() {
        use Transmission::{Bot, Hybrid as Both, User};
        let cases = [
            (Bot, Some(PREMIUM_SPLIT), SPLIT),
            (Both, Some(PREMIUM_SPLIT), PREMIUM_SPLIT),
            (User, Some(PREMIUM_SPLIT), PREMIUM_SPLIT),
            (User, Some(SPLIT), SPLIT),
            (Both, None, SPLIT),
        ];
        for (mode, session, limit) in cases {
            assert_eq!(part_limit(mode, session), limit, "{mode:?} {session:?}");
        }
        let big = 2_500_000_000;
        assert_eq!(via(Both, big, true), Via::User);
        assert_eq!(via(Both, big, false), Via::Bot);
        assert_eq!(via(Both, BOT_PART_LIMIT, true), Via::Bot);
        assert_eq!(via(User, 1, true), Via::User);
    }

    #[test]
    fn a_private_chat_without_a_dump_goes_by_the_bot() {
        let dump = TgTarget::Chat(ChatRef { chat: -1005, thread: None });
        let dump = Destination::Telegram { chat: Some(dump), copy: None, pm: None };
        assert_eq!(mode(&UploadJob::owner(FileSet::default(), dump), &Hybrid), Transmission::Hybrid);
        let none = Destination::leech();
        assert_eq!(mode(&UploadJob::owner(FileSet::default(), none), &Hybrid), Transmission::Bot);
    }
}
