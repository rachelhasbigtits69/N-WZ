//! HyperUL: with `USE_HYPER`, files over 10 MiB go through the least loaded helper bot, helper user or user session,
//! side by side. `on`: enabled; `seats`: those that may send to the chat; `pick`: a seat for a size; `parallel`: sends
//! in flight; `engine`: status label.

use rmlx_telegram::lease::{Lease, Loads, Seat};
use rmlx_types::{BOT_PART_LIMIT, ChatRef, OptionValue, Settings, Transmission};

const DIRECT: u64 = 10 << 20;

pub(crate) fn on(settings: &dyn Settings) -> bool {
    !matches!(settings.get("USE_HYPER"), Some(OptionValue::Bool(false)))
}

pub(crate) fn seats(all: Vec<Seat>, mode: Transmission, chat: ChatRef) -> Vec<Seat> {
    if chat.chat > 0 {
        return Vec::new();
    }
    let bot = |seat: &Seat| matches!(seat, Seat::HelperBot(_));
    all.into_iter()
        .filter(|seat| match mode {
            Transmission::Hybrid => true,
            Transmission::Bot => bot(seat),
            Transmission::User => !bot(seat),
        })
        .collect()
}

pub(crate) fn pick(loads: &Loads, seats: &[Seat], size: u64) -> Option<Lease> {
    let user = |seat: &&Seat| matches!(seat, Seat::HelperUser(_) | Seat::User);
    if size > BOT_PART_LIMIT && seats.iter().any(|s| user(&s)) {
        if seats.contains(&Seat::User) {
            return None;
        }
        return loads.lease(seats.iter().filter(user).copied());
    }
    if size > DIRECT { loads.lease(seats.iter().copied()) } else { None }
}

pub(crate) fn parallel(seats: &[Seat]) -> usize {
    seats.len().max(1)
}

pub(crate) fn engine(base: &str, seats: &[Seat]) -> String {
    if seats.iter().any(|s| matches!(s, Seat::HelperBot(_))) { format!("{base} (HyperUP)") } else { base.to_owned() }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use rmlx_telegram::lease::{Loads, Seat};
    use rmlx_testkit::Env;
    use rmlx_types::{ChatRef, Destination, FileSet, TgTarget, Transmission, UploadJob, Uploader};

    use super::{pick, seats};
    use crate::upload::Leech;
    use crate::upload::target::Settled;
    use crate::upload::testing::{Call, FakeSender, Map};

    const MIB: u64 = 1 << 20;

    #[test]
    fn big_files_take_the_least_loaded_seat_and_huge_ones_a_user() {
        let loads = Loads::default();
        let seats = [Seat::HelperBot(0), Seat::HelperBot(1), Seat::HelperUser(0)];
        let held: Vec<_> = [0, 0, 2].iter().map(|&n| loads.lease([seats[n]])).collect();
        assert_eq!(pick(&loads, &seats, 20 * MIB).map(|l| l.seat()), Some(Seat::HelperBot(1)));
        assert!(pick(&loads, &seats, MIB).is_none(), "a small file goes direct");
        assert_eq!(pick(&loads, &seats, 3000 * MIB).map(|l| l.seat()), Some(Seat::HelperUser(0)));
        assert!(pick(&loads, &[Seat::HelperBot(0), Seat::User], 3000 * MIB).is_none(), "the user session sends it");
        drop(held);
    }

    #[test]
    fn the_mode_and_a_private_chat_narrow_the_seats() {
        let all = vec![Seat::HelperBot(0), Seat::HelperUser(0), Seat::User];
        let group = ChatRef { chat: -1001, thread: None };
        assert_eq!(seats(all.clone(), Transmission::Bot, group), [Seat::HelperBot(0)]);
        assert_eq!(seats(all.clone(), Transmission::User, group), [Seat::HelperUser(0), Seat::User]);
        assert_eq!(seats(all.clone(), Transmission::Hybrid, group), all);
        assert!(seats(all, Transmission::Hybrid, ChatRef { chat: 7, thread: None }).is_empty());
    }

    #[tokio::test]
    async fn files_go_up_side_by_side_and_are_listed_in_order() {
        let env = Env::start().await.unwrap();
        let names = ["a.bin", "b.bin", "c.bin", "d.bin", "e.bin"];
        let delays = names.iter().zip([200, 50, 100, 40, 1]).map(|(n, ms)| ((*n).into(), Duration::from_millis(ms)));
        let seats = vec![Seat::HelperBot(0), Seat::HelperBot(1), Seat::HelperBot(2)];
        let sender = Arc::new(FakeSender { seats, delays: delays.collect(), ..FakeSender::default() });
        let settings = Arc::new(Map::default());
        let leech = Leech {
            sender: Some(Arc::clone(&sender) as _),
            settings,
            loads: Loads::default(),
            settled: Settled::default(),
        };
        let files = FileSet::from(names.iter().map(|n| env.file(n, 8).unwrap()).collect::<Vec<_>>());
        let chat = Some(TgTarget::Chat(ChatRef { chat: -1001, thread: None }));
        let job = UploadJob::owner(files, Destination::Telegram { chat, copy: None, pm: None });
        let uploaded = leech.upload(&job, &env.ctx()).await.unwrap();
        assert_eq!(uploaded.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), names);
        let sent: Vec<String> = sender
            .calls()
            .into_iter()
            .filter_map(|c| if let Call::Send { name, .. } = c { Some(name) } else { None })
            .collect();
        assert_eq!(sent, ["b.bin", "c.bin", "a.bin", "e.bin", "d.bin"], "three at a time, finishing out of order");
    }
}
