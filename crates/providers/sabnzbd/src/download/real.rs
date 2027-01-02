//! Ignored tests against a real SABnzbd: `SABNZBD_TREE` names its folder with a `tool.toml`, else `PATH` is searched.
//! Five starts on localhost with the bot's settings, a download unpacked from a fake news server, a dead news server,
//! SABnzbd killed while working, and its web pages opened without a second login. `news`: the server, silent on
//! articles when `stuck`; `rar`, `yenc`, `nzb`: the post.

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, Ipv6Addr, UdpSocket};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rmlx_net::header::HeaderName;
use rmlx_net::{Client, Method, Request};
use rmlx_testkit::{Env, fixture_bytes};
use rmlx_tools::process::{self, Run};
use rmlx_tools::{Host, Registry, Roots, Supervisor};
use rmlx_types::{
    Archive, DaemonUi, DownloadJob, Downloader, OptionValue, Provider, Settings, Source, TaskCtx, TaskError,
    TaskOptions, Upstream,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

use crate::download::Sab;
use crate::download::daemon::Daemon;

const LIMIT: Duration = Duration::from_secs(120);
const SIZE: usize = 300_000;

struct News(u16);

impl Settings for News {
    fn get(&self, key: &str) -> Option<OptionValue> {
        let server = format!(
            r#"[{{"name": "fake", "host": "127.0.0.1", "port": {}, "username": "u", "password": "p", "ssl": 0,
                "connections": 2, "timeout": 20, "enable": 1}}]"#,
            self.0
        );
        (key == "USENET_SERVERS").then_some(OptionValue::Str(server))
    }
}

fn sab(env: &Env, port: u16) -> Sab {
    let data = env.folder().parent().unwrap().join("bot data");
    let (run, downloads) = (data.join("run"), env.folder());
    let config = std::env::var_os("SABNZBD_TREE").map(|tree| ("sabnzbd".to_owned(), PathBuf::from(tree)));
    let host = Host {
        tools: Arc::new(Registry::discover(Roots::system(BTreeMap::from_iter(config))).unwrap()),
        data,
        settings: Arc::new(News(port)),
        daemon: Arc::new(move |spec| {
            Arc::new(Supervisor::new(spec, run.clone(), downloads.clone(), Arc::new(Instant::now)))
        }),
    };
    let sab = Sab {
        daemon: Daemon::supervised(&host),
        allow_private_urls: false,
        delay: Duration::from_millis(50),
        applied: Mutex::default(),
    };
    assert!(sab.requires().iter().all(|name| host.tools.find(name).is_some()), "{:?}", sab.requires());
    sab
}

fn crc(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |c, _| if c & 1 == 1 { c >> 1 ^ 0xEDB8_8320 } else { c >> 1 })
    })
}

fn rar(name: &str, data: &[u8]) -> Vec<u8> {
    let vint = |n: usize| [n as u8 | 0x80, (n >> 7) as u8 | 0x80, (n >> 14) as u8];
    let block = |body: &[u8]| {
        let sized = [&[body.len() as u8], body].concat();
        [&crc(&sized).to_le_bytes(), sized.as_slice()].concat()
    };
    let mut file = vec![2, 2];
    file.extend(vint(data.len()));
    file.push(4);
    file.extend(vint(data.len()));
    file.push(0x20);
    file.extend(crc(data).to_le_bytes());
    file.extend([0, 0, name.len() as u8]);
    file.extend(name.as_bytes());
    [b"Rar!\x1a\x07\x01\x00", block(&[1, 0, 0]).as_slice(), &block(&file), data, &block(&[5, 0, 0])].concat()
}

fn yenc(name: &str, data: &[u8]) -> Vec<u8> {
    let size = data.len();
    let mut out = format!("=ybegin part=1 total=1 line=128 size={size} name={name}\r\n=ypart begin=1 end={size}\r\n")
        .into_bytes();
    for line in data.chunks(128) {
        let start = out.len();
        for byte in line {
            match byte.wrapping_add(42) {
                byte @ (0 | b'\n' | b'\r' | b'=') => out.extend([b'=', byte.wrapping_add(64)]),
                byte => out.push(byte),
            }
        }
        if out[start] == b'.' {
            out.insert(start, b'.');
        }
        out.extend(b"\r\n");
    }
    out.extend(format!("=yend size={size} part=1 pcrc32={:08x}\r\n", crc(data)).bytes());
    out
}

fn nzb(size: usize) -> DownloadJob {
    let text = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">
        <file poster="a" date="{}" subject="&quot;post.rar&quot; yEnc (1/1)"><groups><group>alt.bin.test</group></groups>
        <segments><segment bytes="{size}" number="1">one@fake</segment></segments></file></nzb>"#,
        std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap().as_secs()
    );
    let opts = TaskOptions { extract: Some(Archive::default()), ..TaskOptions::default() };
    DownloadJob { opts, ..DownloadJob::owner(Source::NzbFile(text.into_bytes())) }
}

async fn news(article: Vec<u8>, stuck: bool) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let article = article.clone();
            tokio::spawn(async move {
                let mut stream = BufReader::new(stream);
                let mut answer = b"200 fake news\r\n".to_vec();
                loop {
                    if stream.get_mut().write_all(&answer).await.is_err() {
                        return;
                    }
                    let mut line = String::new();
                    if stream.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    let head = b"<one@fake>\r\nSubject: post\r\nMessage-ID: <one@fake>\r\n";
                    answer = match line.split_whitespace().next().unwrap_or_default().to_uppercase().as_str() {
                        "AUTHINFO" if line.to_uppercase().contains("USER") => b"381 password\r\n".to_vec(),
                        "AUTHINFO" => b"281 welcome\r\n".to_vec(),
                        "STAT" => b"223 0 <one@fake>\r\n".to_vec(),
                        "HEAD" => [b"221 0 ".as_slice(), head, b".\r\n"].concat(),
                        "ARTICLE" | "BODY" if stuck => std::future::pending().await,
                        "ARTICLE" => [b"220 0 ".as_slice(), head, b"\r\n", &article, b".\r\n"].concat(),
                        "BODY" => [b"222 0 <one@fake>\r\n", article.as_slice(), b".\r\n"].concat(),
                        "QUIT" => return,
                        _ => b"500 what?\r\n".to_vec(),
                    };
                }
            });
        }
    });
    port
}

fn ctx(env: &Env, port: u16) -> TaskCtx {
    TaskCtx { settings: Arc::new(News(port)), ..env.ctx() }
}

#[tokio::test]
#[ignore = "needs SABnzbd"]
async fn a_real_sabnzbd_starts_and_stops_five_times_on_localhost_with_the_bots_settings() {
    let env = Env::start().await.unwrap();
    let lan = UdpSocket::bind("0.0.0.0:0").and_then(|udp| udp.connect("192.0.2.1:9").and(udp.local_addr()));
    for _ in 0..5 {
        let sab = sab(&env, 119);
        let session = tokio::time::timeout(LIMIT, sab.daemon.connect()).await.unwrap().unwrap();
        assert!(session.engine.starts_with("SABnzbd+ v"), "{}", session.engine);
        let port = session.api.addr().port();
        assert!(TcpStream::connect((Ipv6Addr::LOCALHOST, port)).await.is_err());
        if let Ok(lan) = &lan {
            assert!(TcpStream::connect((lan.ip(), port)).await.is_err(), "open on {}", lan.ip());
        }
        assert_eq!(session.api.servers().await.unwrap(), ["fake"]);
        let misc = BTreeMap::from_iter(session.api.misc().await.unwrap());
        for (key, want) in [("check_new_rel", "0"), ("auto_browser", "false"), ("tray_icon", "false")] {
            assert_eq!(misc.get(key).map(String::as_str), Some(want), "{key}");
        }
        assert!(misc["complete_dir"].contains("bot data"), "{}", misc["complete_dir"]);
        drop((session, sab));
        assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.is_err(), "SABnzbd still runs");
    }
}

#[tokio::test]
#[ignore = "needs SABnzbd"]
async fn a_real_sabnzbd_downloads_and_unpacks_a_post() {
    let env = Env::start().await.unwrap();
    let archive = rar("inside.bin", &fixture_bytes(SIZE));
    let port = news(yenc("post.rar", &archive), false).await;
    let sab = sab(&env, port);
    let ctx = ctx(&env, port);
    let done = tokio::time::timeout(LIMIT, sab.download(&nzb(archive.len()), &ctx)).await.unwrap().unwrap();
    let [file] = done.files.files.as_slice() else { panic!("{:?}", done.files) };
    assert_eq!(file.path.extension().unwrap(), "bin", "{}", file.path.display());
    assert_eq!(std::fs::read(env.folder().join(&file.path)).unwrap(), fixture_bytes(SIZE));
    let api = sab.daemon.api().await.unwrap();
    let gone = async {
        while !(api.queue(None).await.unwrap().is_empty() && api.history(None).await.unwrap().is_empty()) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), gone).await.expect("SABnzbd kept the job");
}

#[tokio::test]
#[ignore = "needs SABnzbd"]
async fn a_real_sabnzbd_names_a_dead_news_server_and_drops_the_job() {
    let env = Env::start().await.unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let sab = sab(&env, port);
    let ctx = ctx(&env, port);
    let error = tokio::time::timeout(LIMIT, sab.download(&nzb(SIZE), &ctx)).await.unwrap().unwrap_err();
    assert!(matches!(&error, TaskError::Failed { key, .. } if key == "tg_nzb.failed"), "{error:?}");
    println!("dead news server: {error}");
    assert!(sab.daemon.api().await.unwrap().queue(None).await.unwrap().is_empty());
}

#[tokio::test]
#[ignore = "needs SABnzbd"]
async fn a_real_sabnzbd_killed_while_working_fails_the_task() {
    let env = Env::start().await.unwrap();
    let port = news(Vec::new(), true).await;
    let sab = sab(&env, port);
    let ctx = ctx(&env, port);
    let kill = async {
        while sab.daemon.api().await.is_none() || ctx.progress.snapshot().detail.stage.is_empty() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let record = env.folder().parent().unwrap().join("bot data/run/sabnzbd.pid");
        let text = std::fs::read_to_string(record).unwrap();
        let pid = text.split(' ').next().unwrap();
        let (program, args) = if cfg!(windows) {
            (PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/taskkill.exe"), ["/F", "/PID", pid])
        } else {
            (PathBuf::from("/bin/kill"), ["-s", "KILL", pid])
        };
        let run = Run { args: args.map(Into::into).to_vec(), ..Run::new(program, env.folder()) };
        assert!(process::run(run, |_| ()).await.unwrap().status.success());
    };
    let job = nzb(SIZE);
    let run = async { tokio::join!(sab.download(&job, &ctx), kill) };
    let (result, ()) = tokio::time::timeout(LIMIT, run).await.unwrap();
    let error = result.unwrap_err();
    assert!(matches!(&error, TaskError::Failed { key, .. } if key == "tg_nzb.failed"), "{error:?}");
    println!("killed: {error}");
}

#[tokio::test]
#[ignore = "needs SABnzbd"]
async fn a_real_sabnzbd_opens_its_pages_with_the_upstreams_headers() {
    let env = Env::start().await.unwrap();
    let sab = sab(&env, 119);
    let up = tokio::time::timeout(LIMIT, sab.upstream()).await.unwrap().unwrap();
    let cookie = |up: &Upstream| up.headers.iter().find(|(k, _)| k == "cookie").map(|(_, v)| v.expose().to_owned());
    assert_eq!(cookie(&up), cookie(&sab.upstream().await.unwrap()), "a second login");
    let http = Client::trusted_no_follow(up.addr).unwrap();
    for (path, logged_in) in [("", true), ("config/general", true), ("", false)] {
        let mut request = Request::new(Method::GET, format!("http://{}/{path}", up.addr).parse().unwrap());
        for (name, value) in up.headers.iter().filter(|_| logged_in) {
            request.headers_mut().insert(name.parse::<HeaderName>().unwrap(), value.expose().parse().unwrap());
        }
        let page = http.execute(request).await.unwrap();
        assert_eq!(page.status().is_success(), logged_in, "{path}: {}", page.status());
        let text = page.text().await.unwrap();
        let ours = text.contains("=\"/nzb/static") && !text.contains("form-signin");
        assert_eq!(ours, logged_in, "{path}: a login form, or files outside the panel's own path");
    }
}
