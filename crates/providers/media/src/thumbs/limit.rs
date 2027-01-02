//! Image size limits, checked before ffmpeg decodes an image and on every thumbnail made. `check`: probes and refuses
//! oversized or non-image files; `within`: the byte and pixel caps.

use std::path::Path;

use rmlx_types::{Prober, TaskError};

pub(super) const MAX_BYTES: u64 = 20 * 1024 * 1024;
const MAX_PIXELS: u64 = 50_000_000;

pub(super) async fn check(prober: &dyn Prober, image: &Path) -> Result<(), TaskError> {
    let bytes = tokio::fs::metadata(image).await.map_err(|e| super::failed(&e))?.len();
    let info = prober.probe(image).await?;
    let (Some(width), Some(height)) = (info.width, info.height) else {
        return Err(TaskError::failed("media.not_an_image", image.display().to_string()));
    };
    if within(bytes, width, height) {
        Ok(())
    } else {
        Err(TaskError::failed("media.image_too_large", format!("{bytes} bytes, {width} × {height}")))
    }
}

fn within(bytes: u64, width: u32, height: u32) -> bool {
    bytes <= MAX_BYTES && u64::from(width) * u64::from(height) <= MAX_PIXELS
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use async_trait::async_trait;
    use rmlx_types::{MediaInfo, Prober, Provider, TaskError};

    use super::{check, within};

    struct Sized(u32, u32);

    impl Provider for Sized {
        fn id(&self) -> &str {
            "sized"
        }
    }

    #[async_trait]
    impl Prober for Sized {
        async fn probe(&self, _: &Path) -> Result<MediaInfo, TaskError> {
            Ok(MediaInfo { width: Some(self.0), height: Some(self.1), ..MediaInfo::default() })
        }
    }

    #[tokio::test]
    async fn an_image_is_probed_before_it_is_decoded() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("cover.jpg");
        std::fs::write(&image, [0_u8; 64]).unwrap();
        assert!(check(&Sized(640, 480), &image).await.is_ok());
        let refused = check(&Sized(10_000, 10_000), &image).await.unwrap_err();
        assert!(matches!(&refused, TaskError::Failed { key, .. } if key == "media.image_too_large"), "{refused:?}");
    }

    #[test]
    fn bytes_and_pixels_are_capped() {
        assert!(within(20 * 1024 * 1024, 10_000, 5_000));
        assert!(!within(20 * 1024 * 1024 + 1, 10, 10));
        assert!(!within(1024, 50_000, 50_000));
    }
}
