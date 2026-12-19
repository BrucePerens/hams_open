// SPDX-License-Identifier: AGPL-3.0-or-later
//! In-process mock of the dish's gRPC endpoint (h2c) driving the client and the CLI.

#![allow(clippy::expect_used)]

use bytes::Bytes;
use starlink_dish::wire::{fields, put_field_bytes, put_field_varint};
use starlink_dish::{Dish, Error, SnowMelt};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;

type Seen = Arc<Mutex<Vec<Vec<u8>>>>;

/// How the mock answers a request: gets the decoded `Request` bytes, returns a `Response` or a delay.
struct Mock {
    addr: String,
    seen: Seen,
}

fn msg(num: u32, body: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    put_field_bytes(&mut v, num, body);
    v
}

fn config(mode: u64) -> Vec<u8> {
    let mut c = Vec::new();
    put_field_varint(&mut c, 1, mode);
    put_field_varint(&mut c, 4, 1260);
    put_field_varint(&mut c, 5, 1320);
    c
}

fn status(outage: bool, heating: bool) -> Vec<u8> {
    let mut s = Vec::new();
    let mut info = Vec::new();
    put_field_bytes(&mut info, 1, b"ut01000000-00000000-001b0737");
    put_field_bytes(&mut info, 2, b"rev3_proto2");
    put_field_bytes(&mut info, 3, b"2026.12.09.mr93135");
    s.extend(msg(1, &info));
    let mut st = Vec::new();
    put_field_varint(&mut st, 1, 2203);
    s.extend(msg(2, &st));
    let mut alerts = Vec::new();
    put_field_varint(&mut alerts, 18, 1);
    if heating {
        put_field_varint(&mut alerts, 9, 1);
    }
    s.extend(msg(1005, &alerts));
    let mut obs = Vec::new();
    put_field_varint(&mut obs, 5, 1);
    obs.extend([0x0d]); // field 1, fixed32
    obs.extend(0.25f32.to_le_bytes());
    s.extend(msg(1004, &obs));
    let mut ready = Vec::new();
    put_field_varint(&mut ready, 6, 1);
    s.extend(msg(1019, &ready));
    if outage {
        let mut o = Vec::new();
        put_field_varint(&mut o, 1, 6);
        s.extend(msg(1014, &o));
    }
    s.extend(msg(2000, &config(2)));
    msg(2004, &s)
}

fn history() -> Vec<u8> {
    let mut h = Vec::new();
    put_field_varint(&mut h, 1, 3); // three samples taken: newest is index 2
    let ring: Vec<u8> = [10.0f32, 20.0, 60.0, 30.0]
        .iter()
        .flat_map(|f| f.to_le_bytes())
        .collect();
    put_field_bytes(&mut h, 1012, &ring);
    msg(2006, &h)
}

async fn start(connected: bool, set_reply: Vec<u8>, delay: Duration) -> Mock {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr").to_string();
    let seen: Seen = Arc::default();
    let seen2 = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = listener.accept().await else {
                return;
            };
            let seen = seen2.clone();
            let set_reply = set_reply.clone();
            tokio::spawn(async move {
                let Ok(mut conn) = h2::server::handshake(tcp).await else {
                    return;
                };
                while let Some(Ok((req, mut respond))) = conn.accept().await {
                    let mut body = req.into_body();
                    let mut data = Vec::new();
                    while let Some(Ok(c)) = body.data().await {
                        let _ = body.flow_control().release_capacity(c.len());
                        data.extend_from_slice(&c);
                    }
                    let request = data[5..].to_vec();
                    seen.lock().expect("lock").push(request.clone());
                    tokio::time::sleep(delay).await;
                    let field = fields(&request)
                        .and_then(|f| f.first().map(|x| x.0))
                        .unwrap_or(0);
                    let reply = match field {
                        1004 => status(!connected, false),
                        1007 => history(),
                        2011 => msg(2011, &msg(1, &config(2))),
                        2010 => set_reply.clone(),
                        _ => Vec::new(),
                    };
                    let mut framed = vec![0u8];
                    framed.extend((reply.len() as u32).to_be_bytes());
                    framed.extend(reply);
                    let resp = http::Response::builder()
                        .status(200)
                        .header("content-type", "application/grpc")
                        .body(())
                        .expect("resp");
                    let Ok(mut send) = respond.send_response(resp, false) else {
                        return;
                    };
                    let _ = send.send_data(Bytes::from(framed), false);
                    let mut t = http::HeaderMap::new();
                    t.insert("grpc-status", "0".parse().expect("hv"));
                    let _ = send.send_trailers(t);
                }
            });
        }
    });
    Mock { addr, seen }
}

fn set_ok(mode: u64) -> Vec<u8> {
    msg(2010, &msg(1, &config(mode)))
}

fn dish(m: &Mock) -> Dish {
    Dish {
        addr: m.addr.clone(),
        timeout: Duration::from_secs(3),
    }
}

// Tests [@ANCHOR: starlink_dish_grpc_call]
// Tests [@ANCHOR: starlink_dish_parse_status]
// Tests [@ANCHOR: starlink_dish_history_power]
// Tests [@ANCHOR: starlink_dish_wire_as_f64]
// Tests [@ANCHOR: starlink_dish_wire_fields]
// Tests [@ANCHOR: starlink_dish_wire_varint]
// Tests [@ANCHOR: starlink_dish_wire_put_varint]
// Tests [@ANCHOR: starlink_dish_wire_put_field_bytes]
// Tests [@ANCHOR: starlink_dish_grpc_error_display]
// Tests [@ANCHOR: starlink_dish_grpc_call_inner]
// Tests [@ANCHOR: starlink_dish_grpc_status]
// Tests [@ANCHOR: starlink_dish_grpc_unframe]
// Tests [@ANCHOR: starlink_dish_snow_melt_from_wire]
// Tests [@ANCHOR: starlink_dish_snow_melt_name]
// Tests [@ANCHOR: starlink_dish_reply_sub]
// Tests [@ANCHOR: starlink_dish_reply_text]
// Tests [@ANCHOR: starlink_dish_reply_payload]
// Tests [@ANCHOR: starlink_dish_request]
// Tests [@ANCHOR: starlink_dish_handle]
// Tests [@ANCHOR: starlink_dish_status]
#[tokio::test]
async fn status_reports_connection_alerts_obstruction_config_and_power() {
    let m = start(true, set_ok(0), Duration::ZERO).await;
    let s = dish(&m).status().await.expect("status");
    assert_eq!(s.id, "ut01000000-00000000-001b0737");
    assert_eq!(s.hardware_version, "rev3_proto2");
    assert_eq!(s.uptime_s, 2203);
    assert!(s.connected && s.outage.is_none());
    assert!(s.alert("slow_ethernet_speeds_100") && !s.alert("is_heating"));
    assert!(s.currently_obstructed && s.fraction_obstructed == 0.25);
    assert_eq!(s.config.as_ref().map(|c| c.snow_melt), Some(SnowMelt::Off));
    assert_eq!(s.power_w, Some(60.0));
    assert_eq!(s.power_avg_w, Some(30.0));
    assert_eq!(s.to_json()["config"]["snow_melt_mode"], "off");
}

// Tests [@ANCHOR: starlink_dish_parse_config]
#[tokio::test]
async fn config_reads_snow_melt_and_power_save() {
    let m = start(true, set_ok(0), Duration::ZERO).await;
    let c = dish(&m).config().await.expect("config");
    assert_eq!(c.snow_melt, SnowMelt::Off);
    assert_eq!(
        (c.power_save_start_minutes, c.power_save_duration_minutes),
        (1260, 1320)
    );
}

// Tests [@ANCHOR: starlink_dish_snow_melt_request]
#[test]
fn snow_melt_request_is_the_documented_message() {
    // Request{2010: DishSetConfigRequest{1: DishConfig{1: mode, 1001: true}}}
    assert_eq!(
        starlink_dish::dish::snow_melt_request(SnowMelt::On),
        [0xd2, 0x7d, 0x07, 0x0a, 0x05, 0x08, 0x01, 0xc8, 0x3e, 0x01]
    );
    assert_eq!(
        starlink_dish::dish::snow_melt_request(SnowMelt::Off)[5..7],
        [0x08, 0x02]
    );
    assert_eq!(
        starlink_dish::dish::snow_melt_request(SnowMelt::Auto)[5..7],
        [0x08, 0x00]
    );
}

// Tests [@ANCHOR: starlink_dish_set_snow_melt]
#[tokio::test]
async fn set_sends_the_request_after_a_connected_status_and_checks_the_echo() {
    let m = start(true, set_ok(1), Duration::ZERO).await;
    let c = dish(&m).set_snow_melt(SnowMelt::On).await.expect("set");
    assert_eq!(c.snow_melt, SnowMelt::On);
    let seen = m.seen.lock().expect("lock").clone();
    assert_eq!(seen[0], [0xe2, 0x3e, 0x00], "get_status first (field 1004)");
    assert_eq!(
        seen.last().expect("last"),
        &starlink_dish::dish::snow_melt_request(SnowMelt::On)
    );
}

// Tests [@ANCHOR: starlink_dish_set_snow_melt]
#[tokio::test]
async fn set_is_refused_without_a_connected_dish_and_nothing_is_written() {
    let m = start(false, set_ok(1), Duration::ZERO).await;
    let e = dish(&m)
        .set_snow_melt(SnowMelt::On)
        .await
        .expect_err("refused");
    assert!(matches!(e, Error::Refused(_)), "{e}");
    assert!(
        m.seen.lock().expect("lock").iter().all(|r| r[0] != 0xd2),
        "no set request reached the dish"
    );
}

// Tests [@ANCHOR: starlink_dish_set_snow_melt]
#[tokio::test]
async fn set_fails_when_the_dish_echoes_another_mode_or_an_error() {
    let m = start(true, set_ok(2), Duration::ZERO).await;
    assert!(dish(&m).set_snow_melt(SnowMelt::On).await.is_err());
    let mut bad = Vec::new();
    put_field_bytes(&mut bad, 2, b"nope");
    let m = start(true, msg(2010, &bad), Duration::ZERO).await;
    let e = dish(&m)
        .set_snow_melt(SnowMelt::On)
        .await
        .expect_err("error");
    assert!(e.to_string().contains("nope"));
}

// Tests [@ANCHOR: starlink_dish_grpc_call]
#[tokio::test]
async fn a_silent_dish_times_out_and_a_closed_port_is_an_error() {
    let m = start(true, set_ok(0), Duration::from_secs(5)).await;
    let d = Dish {
        addr: m.addr.clone(),
        timeout: Duration::from_millis(300),
    };
    assert!(matches!(d.status().await, Err(Error::Transport(_))));
    let d = Dish {
        addr: "127.0.0.1:1".into(),
        timeout: Duration::from_secs(1),
    };
    assert!(d.config().await.is_err());
}

// Tests [@ANCHOR: starlink_dish_main]
#[test]
fn cli_set_without_yes_really_does_nothing() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_starlink-dish"))
        .args(["--host", "127.0.0.1:1", "set-snow-melt", "on"])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--yes-really"));
}

// Tests [@ANCHOR: starlink_dish_main]
#[tokio::test]
async fn cli_status_prints_json() {
    let m = start(true, set_ok(0), Duration::ZERO).await;
    let addr = m.addr.clone();
    let out = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_starlink-dish"))
            .args(["--host", &addr, "status"])
            .output()
            .expect("run")
    })
    .await
    .expect("join");
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(v["connected"], true);
}
