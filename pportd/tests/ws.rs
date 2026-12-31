//! Talks to a real server over a real socket, like the web UI does.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

use pportd::app::App;
use pportd::config::Store;
use pportd::hardware::Output;
use pportd::model::{Moment, MonthDay, Port};
use pportd::server;

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<u8>>>);

impl Output for Recorder {
    fn write(&mut self, value: u8) -> std::io::Result<()> {
        self.0.lock().unwrap().push(value);
        Ok(())
    }
}

struct Server {
    addr: SocketAddr,
    app: Arc<App>,
    hw: Recorder,
    dir: tempfile::TempDir,
}

async fn start(web_root: bool) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let (store, port, _) = Store::open(&dir.path().join("pport.json"), None).unwrap();
    let hw = Recorder::default();
    let now = Moment {
        date: MonthDay::new(30, 12),
        hour: 16,
        minute: 0,
    };
    let app = App::with_clock(port, Box::new(hw.clone()), store, Box::new(move || now));

    let web = dir.path().join("www");
    std::fs::create_dir(&web).unwrap();
    std::fs::write(web.join("index.html"), "<h1>pport ui</h1>").unwrap();
    std::fs::write(web.join("settings.html"), "<h1>settings</h1>").unwrap();
    let router = server::router(app.clone(), web_root.then_some(web));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    Server { addr, app, hw, dir }
}

async fn connect(s: &Server) -> Ws {
    connect_async(format!("ws://{}/", s.addr)).await.unwrap().0
}

async fn send(ws: &mut Ws, v: Value) {
    ws.send(Message::text(v.to_string())).await.unwrap();
}

async fn recv(ws: &mut Ws) -> Value {
    let msg = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .expect("no message within 5s")
        .unwrap()
        .unwrap();
    match msg {
        Message::Text(t) => serde_json::from_str(&t).unwrap(),
        other => panic!("unexpected message {other:?}"),
    }
}

async fn nothing_for_a_bit(ws: &mut Ws) {
    let got = tokio::time::timeout(Duration::from_millis(300), ws.next()).await;
    assert!(got.is_err(), "unexpected message: {got:?}");
}

#[tokio::test]
async fn show_set_and_broadcast_to_everyone() {
    let s = start(false).await;
    let mut a = connect(&s).await;
    let mut b = connect(&s).await;

    send(&mut a, json!({"action":"show","id":1})).await;
    let state = recv(&mut a).await;
    assert_eq!(state["type"], "state");
    assert_eq!(state["id"], 1);
    assert_eq!(state["port"]["pins"][0]["label"], "Pin 2");
    nothing_for_a_bit(&mut b).await;

    send(&mut a, json!({"action":"set","pin":4,"state":true})).await;
    for ws in [&mut a, &mut b] {
        let state = recv(ws).await;
        assert_eq!(state["type"], "state");
        assert_eq!(state["port"]["pins"][2]["state"], true);
    }
    assert_eq!(*s.hw.0.lock().unwrap().last().unwrap(), 0b100);

    send(
        &mut b,
        json!({"action":"label","pin":4,"label":"Lumière Noël"}),
    )
    .await;
    assert_eq!(
        recv(&mut a).await["port"]["pins"][2]["label"],
        "Lumière Noël"
    );

    let saved = std::fs::read_to_string(s.dir.path().join("pport.json")).unwrap();
    let saved = Port::from_json(&saved).unwrap();
    assert_eq!(saved.pin(4).unwrap().label, "Lumière Noël");
    assert!(saved.pin(4).unwrap().state);
}

#[tokio::test]
async fn errors_only_reach_the_sender() {
    let s = start(false).await;
    let mut a = connect(&s).await;
    let mut b = connect(&s).await;

    send(&mut a, json!({"action":"toggle","pin":1,"id":"x"})).await;
    let err = recv(&mut a).await;
    assert_eq!(err["type"], "error");
    assert_eq!(err["id"], "x");
    assert!(err["message"].as_str().unwrap().contains("between 2 and 9"));

    a.send(Message::text("this is not json")).await.unwrap();
    assert_eq!(recv(&mut a).await["type"], "error");

    a.send(Message::binary(vec![1u8])).await.unwrap();
    let err = recv(&mut a).await;
    assert!(err["message"].as_str().unwrap().contains("binary"));

    nothing_for_a_bit(&mut b).await;
    assert_eq!(s.hw.0.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn timings_next_trigger_and_timer() {
    let s = start(false).await;
    let mut a = connect(&s).await;

    let xmas = |hour, state| {
        json!({"from":{"day":15,"month":11},"to":{"day":17,"month":1},
               "hour":hour,"minute":30,"state":state})
    };
    send(
        &mut a,
        json!({"action":"setTimings","pin":2,"timings":[xmas(23, false), xmas(16, true)]}),
    )
    .await;
    let state = recv(&mut a).await;
    let timings = state["port"]["pins"][0]["timings"].as_array().unwrap();
    assert_eq!(timings.len(), 2);
    assert_eq!(timings[0]["hour"], 16); // sorted

    // The fake clock says Dec 30, 16:00.
    send(&mut a, json!({"action":"nextTrigger","pin":2})).await;
    assert_eq!(
        recv(&mut a).await,
        json!({"type":"nextTrigger","pin":2,"next":{"hour":16,"minute":30,"state":true}})
    );

    // New Year's Day is inside the Nov 15 -> Jan 17 range.
    let fired = s.app.run_minute(Moment {
        date: MonthDay::new(1, 1),
        hour: 16,
        minute: 30,
    });
    assert_eq!(fired, 1);
    assert_eq!(recv(&mut a).await["port"]["pins"][0]["state"], true);
    assert_eq!(*s.hw.0.lock().unwrap().last().unwrap(), 1);

    send(
        &mut a,
        json!({"action":"deleteTiming","pin":2,"timing":xmas(16, true)}),
    )
    .await;
    let timings = recv(&mut a).await["port"]["pins"][0]["timings"].clone();
    assert_eq!(timings.as_array().unwrap().len(), 1);

    send(&mut a, json!({"action":"clearTimings","pin":2})).await;
    let timings = recv(&mut a).await["port"]["pins"][0]["timings"].clone();
    assert_eq!(timings, json!([]));

    send(
        &mut a,
        json!({"action":"setEnabled","pin":9,"enabled":false}),
    )
    .await;
    assert_eq!(recv(&mut a).await["port"]["pins"][7]["enabled"], false);
}

async fn http_get(addr: SocketAddr, path: &str) -> String {
    let mut tcp = TcpStream::connect(addr).await.unwrap();
    let req = format!("GET {path} HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\r\n");
    tcp.write_all(req.as_bytes()).await.unwrap();
    let mut out = String::new();
    tcp.read_to_string(&mut out).await.unwrap();
    out
}

#[tokio::test]
async fn serves_the_web_ui_next_to_the_websocket() {
    let s = start(true).await;
    let page = http_get(s.addr, "/").await;
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    assert!(page.contains("<h1>pport ui</h1>"));
    assert!(
        http_get(s.addr, "/nope.html")
            .await
            .starts_with("HTTP/1.1 404")
    );

    // The pages link to /settings?pin=N, without .html
    let page = http_get(s.addr, "/settings?pin=3").await;
    assert!(page.contains("<h1>settings</h1>"), "{page}");
    let page = http_get(s.addr, "/settings.html").await;
    assert!(page.contains("<h1>settings</h1>"));
    assert!(http_get(s.addr, "/nope").await.starts_with("HTTP/1.1 404"));
    let page = http_get(s.addr, "/../settings").await;
    assert!(!page.contains("<h1>settings</h1>"), "{page}");

    let mut ws = connect(&s).await;
    send(&mut ws, json!({"action":"show"})).await;
    assert_eq!(recv(&mut ws).await["type"], "state");
}

#[tokio::test]
async fn without_web_root_plain_http_gets_a_hint() {
    let s = start(false).await;
    let page = http_get(s.addr, "/").await;
    assert!(page.starts_with("HTTP/1.1 404"));
    assert!(page.contains("--web-root"));
}
