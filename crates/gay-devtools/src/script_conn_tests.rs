//! What a script's sockets and streams answer, against small servers on this machine.

use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;

fn ask(op: &str, id: &Value, more: Value) -> Value {
    let mut body = json!({"op": op, "id": id});
    for (k, v) in more.as_object().unwrap() {
        body[k] = v.clone();
    }
    perform(&body).unwrap()
}

#[test]
fn a_socket_talks_waits_and_closes() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("ws://{}/room", l.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let mut ws = tungstenite::accept(l.accept().unwrap().0).unwrap();
        ws.send(Message::Ping(vec![1].into())).unwrap();
        let mut ponged = false;
        loop {
            let t = match ws.read().unwrap() {
                Message::Text(t) => t,
                m => {
                    ponged |= matches!(m, Message::Pong(_));
                    continue;
                }
            };
            if t.as_str() == "bye" {
                ws.close(Some(CloseFrame { code: 4000.into(), reason: "bye".into() })).unwrap();
                break;
            }
            ws.send(Message::text(format!("{t}!"))).unwrap();
        }
        while ws.read().is_ok() {}
        // One that refuses, and one the script closes.
        l.accept().unwrap().0.write_all(b"HTTP/1.1 503 Busy\r\ncontent-length: 0\r\n\r\n").unwrap();
        let mut ws = tungstenite::accept(l.accept().unwrap().0).unwrap();
        ponged && matches!(ws.read(), Ok(Message::Close(_)))
    });
    let s = perform(&json!({"op": "socket", "url": url})).unwrap();
    assert_eq!((&s["ok"], &s["status"]), (&json!(true), &json!(101)));
    let id = &s["id"];
    assert_eq!(ask("next", id, json!({"ms": 50})), Value::Null);
    ask("send", id, json!({"text": "a"}));
    ask("send", id, json!({"text": "b"}));
    assert_eq!(ask("next", id, json!({"ms": 5000})), json!({"text": "a!"}));
    assert_eq!(ask("next", id, json!({"ms": 5000})), json!({"text": "b!"}));
    ask("send", id, json!({"text": "bye"}));
    let over = json!({"closed": true, "code": 4000, "reason": "bye"});
    assert_eq!(ask("next", id, json!({"ms": 5000})), over);
    // It stays over, and what is sent then goes nowhere.
    ask("send", id, json!({"text": "c"}));
    assert_eq!(ask("next", id, json!({"ms": 0})), over);
    ask("close", id, json!({}));
    assert!(perform(&json!({"op": "next", "id": id, "ms": 0})).unwrap_err().contains("was closed with conn-close"));

    let no = perform(&json!({"op": "socket", "url": url})).unwrap();
    assert_eq!((&no["ok"], &no["status"], &no["id"]), (&json!(false), &json!(503), &Value::Null), "{no}");
    let s = perform(&json!({"op": "socket", "url": url})).unwrap();
    ask("close", &s["id"], json!({}));
    assert!(server.join().unwrap(), "the server got a pong, and saw the close");
    assert_eq!(perform(&json!({"op": "socket", "url": url})).unwrap()["status"], 0);
}

#[test]
fn a_stream_comes_in_pieces_and_closes_while_it_waits() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/events", l.local_addr().unwrap());
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let server = std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        let (mut s, _) = l.accept().unwrap();
        let head = s.read(&mut buf).unwrap();
        let head = String::from_utf8_lossy(&buf[..head]).to_ascii_lowercase();
        s.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n").unwrap();
        wait.recv().unwrap();
        // The e-acute in two chunks comes out whole.
        s.write_all(b"4\r\ncaf\xc3\r\n").unwrap();
        wait.recv().unwrap();
        s.write_all(b"2\r\n\xa9\n\r\n").unwrap();
        wait.recv().unwrap();
        s.write_all(b"0\r\n\r\n").unwrap();
        // A second one never says a word, until the script hangs up.
        let (mut s, _) = l.accept().unwrap();
        let _ = s.read(&mut buf).unwrap();
        s.write_all(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n").unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        (head, matches!(s.read(&mut buf), Ok(0)))
    });
    let s = perform(&json!({"op": "stream", "url": url, "http": "get", "headers": {"x-a": "1"}})).unwrap();
    assert_eq!((&s["ok"], &s["status"], &s["headers"]["content-type"]), (&json!(true), &json!(200), &json!("text/event-stream")), "{s}");
    let id = &s["id"];
    assert_eq!(ask("next", id, json!({"ms": 50})), Value::Null);
    go.send(()).unwrap();
    assert_eq!(ask("next", id, json!({"ms": 5000})), json!({"text": "caf"}));
    go.send(()).unwrap();
    assert_eq!(ask("next", id, json!({"ms": 5000})), json!({"text": "\u{e9}\n"}));
    go.send(()).unwrap();
    assert_eq!(ask("next", id, json!({"ms": 5000})), json!({"closed": true, "reason": ""}));
    assert!(perform(&json!({"op": "send", "id": id, "text": "x"})).is_ok());

    let s = perform(&json!({"op": "stream", "url": url, "http": "get"})).unwrap();
    ask("close", &s["id"], json!({}));
    let (head, hung_up) = server.join().unwrap();
    assert!(head.contains("x-a: 1"), "{head}");
    assert!(hung_up, "the server saw the script hang up");
    let to_file = perform(&json!({"op": "stream", "url": url, "http": "get", "as": "file", "to": "x"})).unwrap();
    assert!(to_file["error"].as_str().unwrap().contains("piece by piece"), "{to_file}");
}

/// `gay doc` runs a script inside this process, as other tests do beside this one.
#[test]
fn the_end_of_another_script_leaves_a_connection_open() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("ws://{}/", l.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let mut ws = tungstenite::accept(l.accept().unwrap().0).unwrap();
        ws.read().unwrap().to_string()
    });
    let s = perform(&json!({"op": "socket", "url": url})).unwrap();
    let src = "!ys-0\ndefn main():\n  asks:\n    =>: 0\n";
    crate::script::run_embedded("t.ys", src, &[]).unwrap();
    ask("send", &s["id"], json!({"text": "still here"}));
    assert_eq!(server.join().unwrap(), "still here");
    ask("close", &s["id"], json!({}));
}
