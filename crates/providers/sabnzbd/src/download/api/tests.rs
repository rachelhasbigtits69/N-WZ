//! Tests each API call's exact query against the fake, and that the key never leaves the client.

use rmlx_types::Secret;
use serde_json::json;

use super::{Add, Api, ApiError, Done, NzbFile, Slot};
use crate::download::testing::{Added, Fake, KEY};

fn query(fake: &Fake, tail: &str) {
    let seen = fake.requests().last().cloned().unwrap();
    assert_eq!(seen.form, format!("apikey={KEY}&output=json&{tail}"), "{seen:?}");
}

#[tokio::test]
async fn every_call_sends_its_exact_query_and_parses_its_answer() {
    let fake = Fake::start();
    let api = Api::new(fake.port, &Secret::new(KEY)).unwrap();

    assert_eq!(api.version().await.unwrap(), "4.3.2");
    query(&fake, "mode=version");

    api.set_server(&[("name".into(), "main".into()), ("host".into(), "news.example.com".into())]).await.unwrap();
    query(&fake, "mode=set_config&section=servers&name=main&host=news.example.com");
    assert_eq!(api.servers().await.unwrap(), vec!["main".to_owned()]);
    query(&fake, "mode=get_config&section=servers");
    api.delete_server("main").await.unwrap();
    query(&fake, "mode=del_config&section=servers&keyword=main");
    assert!(api.servers().await.unwrap().is_empty());

    let mut misc = api.misc().await.unwrap();
    misc.sort();
    assert_eq!(misc, vec![("api_key".to_owned(), KEY.to_owned()), ("bandwidth_max".to_owned(), "125M".to_owned())]);
    query(&fake, "mode=get_config&section=misc");
    api.set_misc("bandwidth_max", "50M").await.unwrap();
    query(&fake, "mode=set_config&section=misc&keyword=bandwidth_max&value=50M");
    api.reset_misc(&["bandwidth_max".to_owned()]).await.unwrap();
    query(&fake, "mode=set_config_default&keyword=bandwidth_max");

    api.create_category("7", "tv").await.unwrap();
    query(&fake, "mode=set_config&section=categories&name=7&dir=tv");
    api.delete_category("7").await.unwrap();
    query(&fake, "mode=del_config&section=categories&keyword=7");

    let nzb = vec![0x89, b'N', b'Z', b'B', 0xff];
    let id = api
        .add_file(&Add {
            nzb: nzb.clone(),
            name: "Show".into(),
            password: "pw".into(),
            category: "tv".into(),
            priority: 1,
            pp: 3,
        })
        .await
        .unwrap();
    assert_eq!(id, "SABnzbd_nzo_1");
    query(&fake, "mode=addfile&nzbname=Show&password=pw&cat=tv&priority=1&pp=3");
    assert_eq!(
        fake.state.lock().unwrap().added,
        vec![Added { nzb, name: "Show".into(), cat: "tv".into(), priority: 1, pp: 3, password: "pw".into() }]
    );

    fake.state.lock().unwrap().queue = vec![json!({
        "nzo_id": "ID", "filename": "Show", "status": "Downloading", "cat": "tv", "mb": "1277.65",
        "mbleft": "1271.59", "percentage": "0", "timeleft": "0:16:44", "labels": ["TOO LARGE", "DUPLICATE"],
    })];
    assert_eq!(
        api.queue(None).await.unwrap(),
        vec![Slot {
            id: "ID".into(),
            name: "Show".into(),
            status: "Downloading".into(),
            mb: 1277.65,
            mbleft: 1271.59,
            timeleft: "0:16:44".into(),
            labels: vec!["TOO LARGE".into(), "DUPLICATE".into()],
        }]
    );
    query(&fake, "mode=queue");
    assert_eq!(api.queue(Some("ID")).await.unwrap().len(), 1);
    query(&fake, "mode=queue&nzo_ids=ID");

    fake.state.lock().unwrap().history = vec![
        json!({"nzo_id": "H1", "name": "Done", "status": "Completed", "fail_message": "", "action_line": "",
               "category": "tv", "bytes": 2436906376u64, "storage": "C:/Complete/Done"}),
        json!({"nzo_id": "H2"}),
    ];
    assert_eq!(
        api.history(None).await.unwrap(),
        vec![
            Done {
                id: "H1".into(),
                status: "Completed".into(),
                fail_message: String::new(),
                action_line: String::new(),
                bytes: 2436906376,
            },
            Done { id: "H2".into(), ..Done::default() },
        ]
    );
    query(&fake, "mode=history");
    assert_eq!(api.history(Some("H1")).await.unwrap().len(), 1);
    query(&fake, "mode=history&nzo_ids=H1");

    api.pause("ID").await.unwrap();
    query(&fake, "mode=queue&name=pause&value=ID");
    assert_eq!(api.queue(Some("ID")).await.unwrap()[0].status, "Paused");
    api.resume("ID").await.unwrap();
    query(&fake, "mode=queue&name=resume&value=ID");
    assert_eq!(api.queue(Some("ID")).await.unwrap()[0].status, "Downloading");
    api.pause_all().await.unwrap();
    query(&fake, "mode=pause");
    api.resume_all().await.unwrap();
    query(&fake, "mode=resume");

    assert!(api.delete_job("ID", true).await.unwrap());
    query(&fake, "mode=queue&name=delete&value=ID&del_files=1");
    assert!(api.queue(None).await.unwrap().is_empty());
    assert!(api.delete_history("H1", true).await.unwrap());
    query(&fake, "mode=history&name=delete&value=H1&archive=0&del_files=1");
    assert_eq!(api.history(None).await.unwrap(), vec![Done { id: "H2".into(), ..Done::default() }]);

    fake.state.lock().unwrap().files = vec![json!({"nzf_id": "F1", "filename": "a.par2", "bytes": "52161.00"})];
    assert_eq!(api.files("ID").await.unwrap(), vec![NzbFile { id: "F1".into(), name: "a.par2".into(), bytes: 52161 }]);
    query(&fake, "mode=get_files&value=ID");
    api.remove_files("ID", &["F1".to_owned()]).await.unwrap();
    query(&fake, "mode=queue&name=delete_nzf&value=ID&value2=F1");
    assert!(fake.state.lock().unwrap().files.is_empty());
}

#[tokio::test]
async fn the_key_never_leaves_the_client() {
    let fake = Fake::start();
    match Api::new(fake.port, &Secret::new("an-intruder-key")).unwrap().version().await {
        Err(ApiError::Refused(text)) => {
            assert!(text.contains("API Key Incorrect"), "{text}");
            assert!(!text.contains("an-intruder-key"), "{text}");
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
    let api = Api::new(fake.port, &Secret::new(KEY)).unwrap();
    let debug = format!("{api:?}");
    assert!(debug.contains("port") && !debug.contains(KEY), "{debug}");
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    match Api::new(port, &Secret::new(KEY)).unwrap().version().await {
        Err(error @ ApiError::Transport(_)) => assert!(!error.to_string().contains(KEY), "{error}"),
        other => panic!("expected a transport error, got {other:?}"),
    }
}
