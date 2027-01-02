//! `check`: allowlist of SABnzbd `[misc]` keys the owner may set; anything naming paths, scripts, address or login is
//! refused.

const ALLOWED: &[&str] = &[
    "action_on_unwanted_extensions",
    "assembler_max_queue_size",
    "auto_disconnect",
    "bandwidth_max",
    "bandwidth_perc",
    "cache_limit",
    "cleanup_list",
    "deobfuscate_final_filenames",
    "direct_unpack",
    "direct_unpack_threads",
    "direct_write",
    "downloader_sleep_time",
    "dupes_propercheck",
    "enable_7zip",
    "enable_all_par",
    "enable_filejoin",
    "enable_multipar",
    "enable_par_cleanup",
    "enable_recursive",
    "enable_tsjoin",
    "enable_unrar",
    "fail_hopeless_jobs",
    "fast_fail",
    "flat_unpack",
    "history_retention",
    "ignore_samples",
    "ignore_unrar_dates",
    "max_art_tries",
    "max_url_retries",
    "new_nzb_on_failure",
    "no_dupes",
    "no_series_dupes",
    "no_smart_dupes",
    "overwrite_files",
    "pause_on_pwrar",
    "pre_check",
    "process_unpacked_par2",
    "propagation_delay",
    "quick_check_ext_ignore",
    "quota_day",
    "quota_period",
    "quota_resume",
    "quota_size",
    "receive_threads",
    "replace_dots",
    "replace_spaces",
    "replace_underscores",
    "req_completion_rate",
    "safe_postproc",
    "sanitize_safe",
    "sfv_check",
    "size_limit",
    "top_only",
    "unwanted_extensions",
    "unwanted_extensions_mode",
];

pub fn check(name: &str) -> Result<(), String> {
    let name = name.trim();
    if ALLOWED.contains(&name) { Ok(()) } else { Err(name.to_owned()) }
}

#[cfg(test)]
mod tests {
    use super::check;

    #[test]
    fn a_tuning_key_passes_and_one_that_names_a_path_or_the_login_does_not() {
        assert_eq!(check(" bandwidth_max "), Ok(()));
        for refused in ["script_dir", "api_key", "complete_dir", "host", "pre_script", "password", "url_base", ""] {
            assert_eq!(check(refused), Err(refused.into()), "{refused}");
        }
    }
}
