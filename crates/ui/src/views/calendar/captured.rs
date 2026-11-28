use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use mono_agents::linear::client::{Client, Secret};
use mono_agents::linear::sprint::Which;
use mono_core::settings::LinearSettings;
use mono_core::zone::LocalZone;
use time::macros::datetime;

use super::jobs::fetch_with;
use super::model::doc::SprintDoc;

const REPLIES: [&str; 3] = [
    include_str!("../../../../../tests/fixtures/linear/team_states.json"),
    include_str!("../../../../../tests/fixtures/linear/cycle_current.json"),
    include_str!("../../../../../tests/fixtures/linear/cycle_labels.json"),
];

const WAIT: Duration = Duration::from_secs(5);

fn request(stream: &mut TcpStream) {
    let mut data = Vec::new();
    let mut chunk = [0u8; 4096];
    while let Ok(n) = stream.read(&mut chunk) {
        data.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&data);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            continue;
        };
        let want = head
            .to_ascii_lowercase()
            .lines()
            .find_map(|l| l.strip_prefix("content-length:")?.trim().parse().ok())
            .unwrap_or(0usize);
        if body.len() >= want || n == 0 {
            return;
        }
    }
}

fn serve(listener: &TcpListener) -> std::io::Result<()> {
    for body in REPLIES {
        let (mut stream, _) = listener.accept()?;
        stream.set_read_timeout(Some(WAIT))?;
        request(&mut stream);
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(head.as_bytes())?;
        stream.write_all(body.as_bytes())?;
    }
    Ok(())
}

pub(crate) fn doc(zone: &LocalZone) -> Result<Arc<SprintDoc>, Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let server = std::thread::spawn(move || serve(&listener));
    let client = Client::new(format!("http://{addr}/graphql"), Secret::new("captured"))?;
    let linear = LinearSettings {
        team: "ENG".into(),
        ..LinearSettings::default()
    };
    let now = datetime!(2026-10-16 08:00 UTC);
    let got = fetch_with(&client, &linear, zone, now, Which::Active);
    match server.join() {
        Ok(result) => result?,
        Err(_) => return Err("the captured listener stopped".into()),
    }
    Ok(got?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_captured_cycle_is_read_through_the_real_client() {
        let doc = doc(&LocalZone::utc()).unwrap();
        let cycle = doc.cycle.as_ref().unwrap();
        assert_eq!((cycle.number, cycle.name.as_str()), (76, "2026 | Week 42"));
        assert_eq!(doc.issues.len(), 18);
        assert_eq!(doc.today().to_string(), "2026-10-16");
        assert!(doc.plan.total_hours > 0);
    }
}
