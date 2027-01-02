//! Names the plugin a link or flag needs when none is installed. `page`: the plugin for a file-host page, which would
//! otherwise be saved as a web page; `debrid`: the plugin behind `-ad` or `-rd`; `FILE_HOSTS`: the `direct_links`
//! sites.

use rmlx_types::TaskError;

use crate::registry::RegistryError;

const FILE_HOSTS: &str = "\
    1024tera.com 1024terabox.com 1drv.ms 1fichier.com 4funbox.com akmfiles.com akmfls.xyz berkasdrive.com \
    buzzheavier.com bzzhr.co bzzhr.to devuploads.com disk.yandex.com disk.yandex.ru do0od.com d000d.com \
    d0o0d.com dood.cx dood.la dood.pm dood.re dood.sh dood.so dood.stream dood.to dood.video dood.watch dood.wf \
    dood.ws dood.yt doods.pro doods.yt doodstream.co doodstream.com dooood.com ds2play.com ds2video.com \
    easyupload.io embedwish.com filelions.co filelions.live filelions.online filelions.site filelions.to \
    freeterabox.com fuckingfast.co gibibox.com goaibox.com gofile.io hxfile.co instagram.com krakenfiles.com \
    linkbox.cloud linkbox.to lulacloud.com mediafile.cc mediafire.com mirrobox.com momerybox.com mp4upload.com \
    mycloudz.cc nephobox.com osdn.net pixeldra.in pixeldrain.com qiwi.gg racaty.com racaty.io racaty.net send.cm \
    shrdsk.me solidfiles.com sourceforge.net streamhub.ink streamhub.to streamta.pe streamtape.cc streamtape.co \
    streamtape.com streamtape.net streamtape.to streamtape.xyz streamvid.net streamwish.to swisstransfer.com \
    telbx.net teltobx.net terabox.app terabox.club terabox.com teraboxapp.com teraboxlink.com teraboxshare.com \
    terafileshare.com terasharelink.com transfer.it u.pcloud.link upload.ee uploadhaven.com we.tl wetransfer.com \
    wishfast.top yadi.sk";

pub(super) fn page(url: &str) -> Option<TaskError> {
    let url = rmlx_net::Url::parse(url).ok()?;
    let host = url.host_str()?;
    let known = |site: &str| host.strip_suffix(site).is_some_and(|rest| rest.is_empty() || rest.ends_with('.'));
    FILE_HOSTS.split_whitespace().any(known).then(|| plugin("pipeline.needs_plugin", "direct_links"))
}

pub(super) fn debrid(id: &str, error: &RegistryError) -> TaskError {
    match error {
        RegistryError::Unavailable(_) => plugin("pipeline.needs_debrid", id),
        _ => TaskError::with_args("pipeline.debrid", &[("id", id)], error.to_string()),
    }
}

fn plugin(key: &str, id: &str) -> TaskError {
    TaskError::with_args(key, &[("plugin", id)], format!("the `{id}` plugin isn't installed"))
}

#[cfg(test)]
mod tests {
    use super::page;

    #[test]
    fn only_file_host_pages_name_the_plugin() {
        for link in ["https://www.mediafire.com/file/x/a.zip/file", "https://gofile.io/d/x", "https://1fichier.com/?x"]
        {
            assert!(page(link).is_some(), "{link}");
        }
        for link in ["https://example.com/a", "https://notgofile.io/d/x", "https://gofile.io.example.com/", "nonsense"]
        {
            assert!(page(link).is_none(), "{link}");
        }
    }
}
