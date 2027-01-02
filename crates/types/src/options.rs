//! Checks of tool options from settings and task flags: names a provider drops or refuses, one module per tool.

pub mod aria2;
pub mod qbit;
pub mod rclone_conf;
pub mod sabnzbd;
pub mod ytdlp;

#[cfg(test)]
mod tests {
    use super::{aria2, qbit};

    #[test]
    fn each_daemon_allows_one_option_and_refuses_another_by_name() {
        assert_eq!(aria2::check("max-connection-per-server"), Ok(()));
        assert_eq!(aria2::check("on-download-complete"), Err("on-download-complete".into()));
        assert_eq!(qbit::check("max_ratio"), Ok(()));
        assert_eq!(qbit::check("autorun_program"), Err("autorun_program".into()));
    }
}
