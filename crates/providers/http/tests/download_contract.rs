//! Runs the downloader contract suite for `http`.

use std::time::Duration;

use rmlx_provider_http::Http;
use rmlx_testkit::downloader_contract;

downloader_contract!(|_env| Http::new(false).retries(2, Duration::from_millis(10)));
