// The guide shown on docs.rs. Each module is one page, and its text is the file of the same name in `docs/`.

#![doc = include_str!("../docs/index.md")]

#[doc = include_str!("../docs/first_test.md")]
pub mod first_test {}
#[doc = include_str!("../docs/fakes.md")]
pub mod fakes {}
#[doc = include_str!("../docs/command.md")]
pub mod command {}
#[doc = include_str!("../docs/resolver.md")]
pub mod resolver {}
#[doc = include_str!("../docs/downloader.md")]
pub mod downloader {}
#[doc = include_str!("../docs/uploader.md")]
pub mod uploader {}
#[doc = include_str!("../docs/search.md")]
pub mod search {}
#[doc = include_str!("../docs/extractor.md")]
pub mod extractor {}
#[doc = include_str!("../docs/compressor.md")]
pub mod compressor {}
#[doc = include_str!("../docs/checks.md")]
pub mod checks {}
#[doc = include_str!("../docs/differences.md")]
pub mod differences {}
#[doc = include_str!("../docs/troubleshooting.md")]
pub mod troubleshooting {}
