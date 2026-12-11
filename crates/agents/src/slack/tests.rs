use super::*;
use crate::linear::testserver::serve;

const TOKEN: &str = "xoxp-0000000000-test-token";

fn fixture(name: &str) -> Vec<u8> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/slack");
    std::fs::read(format!("{dir}/{name}")).unwrap()
}

fn base(endpoint: &str) -> String {
    endpoint.trim_end_matches("/graphql").to_owned()
}

fn form_of(request: &str) -> HashMap<String, String> {
    let body = request.split_once("\r\n\r\n").unwrap().1;
    body.split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| {
            let v = v.replace('+', " ");
            let decoded = percent(&v);
            (k.to_owned(), decoded)
        })
        .collect()
}

fn percent(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() + 1 {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap();
            out.push(u8::from_str_radix(hex, 16).unwrap());
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

#[test]
fn a_message_link_names_its_channel_message_and_thread() {
    let reply = "https://acme.slack.com/archives/C024BE91L/p1733900100000200?thread_ts=1733900000.000100&cid=C024BE91L";
    assert_eq!(
        parse_link(reply),
        Ok(Place {
            channel: "C024BE91L".into(),
            message: Some("1733900100.000200".into()),
            thread: Some("1733900000.000100".into()),
        })
    );
    let top = parse_link("https://acme.slack.com/archives/C024BE91L/p1733900000000100").unwrap();
    assert_eq!(top.root(), Some("1733900000.000100"));
    let channel = parse_link("https://acme.slack.com/archives/C024BE91L/").unwrap();
    assert_eq!((channel.message.as_deref(), channel.root()), (None, None));
    for bad in [
        "http://acme.slack.com/archives/C024BE91L",
        "https://example.com/archives/C024BE91L",
        "https://acme.slack.com/messages/C024BE91L",
        "https://acme.slack.com/archives/c024be91l",
        "https://acme.slack.com/archives/C024BE91L/x1733900000000100",
        "https://acme.slack.com/archives/C024BE91L/p17",
        "https://acme.slack.com/archives/C024BE91L/p1733900000000100?thread_ts=17339;rm",
    ] {
        assert!(matches!(parse_link(bad), Err(Error::Link(_))), "{bad}");
    }
}

#[test]
fn a_thread_reads_every_reply_and_names_each_author_once() {
    let server = serve(vec![
        (200, fixture("replies.json")),
        (200, fixture("user_a.json")),
        (200, fixture("user_b.json")),
    ]);
    let c = Client::new(&base(&server.endpoint), TOKEN).unwrap();
    let place = parse_link("https://acme.slack.com/archives/C024BE91L/p1733900000000100").unwrap();
    let t = c.thread(&place).unwrap();
    let said: Vec<(&str, &str)> = t
        .messages
        .iter()
        .map(|m| (m.author.as_str(), m.text.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            (
                "acme-dev",
                "Please give acme-dev read access to the analytics database"
            ),
            ("Acme Ops", "Which cluster?"),
            ("acme-dev", "ClickHouse prod, read only"),
        ]
    );
    assert!(!t.more);
    let sent = server.finish();
    assert_eq!(sent.len(), 3, "one users.info per author");
    assert!(sent[0].starts_with("POST /conversations.replies "));
    assert!(
        sent[0]
            .to_ascii_lowercase()
            .contains(&format!("authorization: bearer {TOKEN}"))
    );
    let form = form_of(&sent[0]);
    assert_eq!(form["channel"], "C024BE91L");
    assert_eq!(form["ts"], "1733900000.000100");
    assert!(
        sent.iter()
            .all(|r| !r.split_once("\r\n\r\n").unwrap().1.contains(TOKEN))
    );
}

#[test]
fn a_post_answers_in_the_thread_of_a_message_and_at_the_top_of_a_channel() {
    let server = serve(vec![
        (200, fixture("posted.json")),
        (200, fixture("posted.json")),
    ]);
    let c = Client::new(&base(&server.endpoint), TOKEN).unwrap();
    let reply =
        "https://acme.slack.com/archives/C024BE91L/p1733900100000200?thread_ts=1733900000.000100";
    let text = "Done: read only on analytics & prod";
    let posted = c.post(&parse_link(reply).unwrap(), text).unwrap();
    assert_eq!(posted.ts, "1733900300.000400");
    assert_eq!(posted.thread.as_deref(), Some("1733900000.000100"));
    let channel = parse_link("https://acme.slack.com/archives/C024BE91L").unwrap();
    assert_eq!(c.post(&channel, "hello").unwrap().thread, None);
    let sent = server.finish();
    assert!(sent[0].starts_with("POST /chat.postMessage "));
    let form = form_of(&sent[0]);
    assert_eq!(form["text"], text);
    assert_eq!(form["thread_ts"], "1733900000.000100");
    assert!(!form_of(&sent[1]).contains_key("thread_ts"));
}

#[test]
fn a_refusal_names_slacks_error_and_a_429_its_wait() {
    let server = serve(vec![
        (200, fixture("not_in_channel.json")),
        (429, b"{}".to_vec()),
    ]);
    let c = Client::new(&base(&server.endpoint), TOKEN).unwrap();
    let place = parse_link("https://acme.slack.com/archives/C024BE91L").unwrap();
    assert_eq!(
        c.post(&place, "x"),
        Err(Error::Refused("not_in_channel".into()))
    );
    assert_eq!(c.post(&place, "x"), Err(Error::Limited(30)));
    server.finish();
    assert!(matches!(
        Client::new("http://slack.example.com/api", TOKEN),
        Err(Error::InsecureEndpoint)
    ));
}
