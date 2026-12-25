// SPDX-License-Identifier: AGPL-3.0-or-later
//! A virtual rotator: the far end of the rotctld and GS-232 protocols with a slewing model, so the
//! engines, the command handle and the transports can be tested without a rotator. It speaks the
//! protocol a real controller or a `rotctld` speaks, moves toward its target at the description's
//! slew rate, refuses targets outside its travel, and can be made stuck (accepts commands, never
//! moves), silent (never answers) or slow.
//!
//! [`VirtualRotator`] is sans-IO (time is passed in); [`serve_virtual_rotator`] serves one on a
//! TCP listener.

use crate::rotator::{RotatorDescription, RotatorProtocol};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::runtime::Handle;
use tokio::task::JoinHandle;
use tokio::time::Instant;

// [@ANCHOR: radioctl_station_virtual_rotator_rotator_state]
/// What the virtual rotator is doing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RotatorState {
    /// Where it is now, degrees.
    pub az: f32,
    /// Where it is now, degrees.
    pub el: f32,
    /// Where it is going.
    pub target_az: f32,
    /// Where it is going.
    pub target_el: f32,
}

// [@ANCHOR: radioctl_station_virtual_rotator_virtual_rotator]
/// The sans-IO virtual rotator.
pub struct VirtualRotator {
    desc: RotatorDescription,
    state: RotatorState,
    last: Duration,
    /// Accepts commands and never moves.
    pub stuck: bool,
    /// Never answers.
    pub silent: bool,
    /// Rot2Prog replies carry digit bytes 0 to 9 (as Hamlib reads them) instead of ASCII digits.
    pub raw_digits: bool,
    /// The rotation speed level a GS-232 `Xn` set (0 until one is).
    speed: u8,
    /// The bearing a DCU's `AP1` set, which `AM1` starts.
    pending: f32,
    received: Vec<String>,
    buffer: Vec<u8>,
}

// [@ANCHOR: radioctl_station_vrot_step]
/// Moves `from` toward `to` by at most `amount`.
fn step(from: f32, to: f32, amount: f32) -> f32 {
    if (to - from).abs() <= amount {
        to
    } else if to > from {
        from + amount
    } else {
        from - amount
    }
}

impl VirtualRotator {
    // [@ANCHOR: radioctl_station_vrot_new]
    /// A rotator at its minimum travel, at rest.
    pub fn new(desc: RotatorDescription) -> VirtualRotator {
        let state = RotatorState {
            az: desc.az_min,
            el: desc.el_min,
            target_az: desc.az_min,
            target_el: desc.el_min,
        };
        VirtualRotator {
            desc,
            state,
            last: Duration::ZERO,
            stuck: false,
            silent: false,
            raw_digits: true,
            pending: 0.0,
            speed: 0,
            received: Vec::new(),
            buffer: Vec::new(),
        }
    }

    // [@ANCHOR: radioctl_station_vrot_advance]
    /// Lets time pass: moves toward the target at the slew rate unless stuck.
    pub fn advance(&mut self, now: Duration) {
        let dt = now.saturating_sub(self.last).as_secs_f32();
        self.last = now.max(self.last);
        if self.stuck {
            return;
        }
        let amount = dt * self.desc.slew_deg_per_s;
        self.state.az = step(self.state.az, self.state.target_az, amount);
        self.state.el = step(self.state.el, self.state.target_el, amount);
    }

    // [@ANCHOR: radioctl_station_vrot_state]
    /// The state now.
    pub fn state(&mut self, now: Duration) -> RotatorState {
        self.advance(now);
        self.state
    }

    // [@ANCHOR: radioctl_station_vrot_speed]
    /// The rotation speed level set by `Xn`, 0 when none has been.
    pub fn speed(&self) -> u8 {
        self.speed
    }

    // [@ANCHOR: radioctl_station_vrot_received]
    /// Every command line received, in order.
    pub fn received(&self) -> &[String] {
        &self.received
    }

    // [@ANCHOR: radioctl_station_vrot_set_target]
    /// Accepts a target if it is inside the travel.
    fn set_target(&mut self, az: f32, el: f32) -> bool {
        let el = if self.desc.has_elevation { el } else { 0.0 };
        if !self.desc.contains(az, el) {
            return false;
        }
        self.state.target_az = az;
        self.state.target_el = el;
        true
    }

    // [@ANCHOR: radioctl_station_vrot_feed]
    /// Bytes from the client; returns the reply bytes (none when silent).
    pub fn feed(&mut self, bytes: &[u8], now: Duration) -> Vec<u8> {
        self.advance(now);
        self.buffer.extend_from_slice(bytes);
        if self.buffer.len() > 4096 {
            self.buffer.clear();
        }
        if self.desc.protocol == RotatorProtocol::Rot2Prog {
            return self.rot2prog_frames();
        }
        let mut out = Vec::new();
        let end = match self.desc.protocol {
            RotatorProtocol::Dcu => b';',
            RotatorProtocol::Rotctld
            | RotatorProtocol::Easycomm1
            | RotatorProtocol::Easycomm2
            | RotatorProtocol::Easycomm3 => b'\n',
            _ => b'\r',
        };
        while let Some(at) = self.buffer.iter().position(|b| *b == end) {
            let raw: Vec<u8> = self.buffer.drain(..=at).collect();
            let text = String::from_utf8_lossy(&raw).trim().to_string();
            if text.is_empty() {
                continue;
            }
            self.received.push(text.clone());
            let reply = match self.desc.protocol {
                RotatorProtocol::Rotctld => self.rotctld(&text),
                RotatorProtocol::Gs232 => self.gs232(&text),
                RotatorProtocol::Easycomm1
                | RotatorProtocol::Easycomm2
                | RotatorProtocol::Easycomm3 => self.easycomm(&text),
                RotatorProtocol::Rot2Prog => Vec::new(), // served by rot2prog_frames
                RotatorProtocol::Dcu => self.dcu(&text),
            };
            if !self.silent {
                out.extend_from_slice(&reply);
            }
        }
        out
    }

    // [@ANCHOR: radioctl_station_vrot_rotctld]
    /// One rotctld command line.
    fn rotctld(&mut self, text: &str) -> Vec<u8> {
        let mut words = text.split_whitespace();
        match words.next() {
            Some("P") => {
                let az = words.next().and_then(|w| w.parse::<f32>().ok());
                let el = words.next().and_then(|w| w.parse::<f32>().ok());
                match (az, el) {
                    (Some(az), Some(el)) if self.set_target(az, el) => b"RPRT 0\n".to_vec(),
                    (Some(_), Some(_)) => b"RPRT -1\n".to_vec(),
                    _ => b"RPRT -8\n".to_vec(),
                }
            }
            Some("p") => format!("{:.6}\n{:.6}\n", self.state.az, self.state.el).into_bytes(),
            Some("S") => {
                self.state.target_az = self.state.az;
                self.state.target_el = self.state.el;
                b"RPRT 0\n".to_vec()
            }
            Some("K") => {
                let park = self.desc.park;
                match park {
                    Some(p) if self.set_target(p.az, p.el) => b"RPRT 0\n".to_vec(),
                    _ => b"RPRT -11\n".to_vec(),
                }
            }
            _ => b"RPRT -4\n".to_vec(),
        }
    }

    // [@ANCHOR: radioctl_station_vrot_dcu]
    /// One DCU command (its `;` may still be on): `AP1nnn` stores a target bearing, `AM1` starts
    /// the rotation to it (ignored when the stored bearing is outside the travel), `AS1` stops.
    /// Nothing is ever answered, as a DCU-3 sends nothing back.
    fn dcu(&mut self, text: &str) -> Vec<u8> {
        let text = text.trim_end_matches(';');
        if let Some(n) = text.strip_prefix("AP1") {
            if let Ok(az) = n.trim().parse::<f32>() {
                self.pending = az;
            }
        } else if text == "AM1" {
            let az = self.pending;
            self.set_target(az, 0.0);
        } else if text == "AS1" {
            self.state.target_az = self.state.az;
        }
        Vec::new()
    }

    // [@ANCHOR: radioctl_station_vrot_rot2prog]
    /// Serves every complete 13-byte Rot2Prog frame in the buffer (bytes before a `W` are
    /// dropped): set `0x2F` moves (a target outside the travel is ignored, nothing is answered),
    /// status `0x1F` and stop `0x0F` answer the 12-byte position reply (stop first freezes the
    /// rotator). The pulses-per-degree byte of a reply is the description's.
    fn rot2prog_frames(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            while self.buffer.first().is_some_and(|b| *b != 0x57) {
                self.buffer.remove(0);
            }
            if self.buffer.len() < 13 {
                return out;
            }
            let f: Vec<u8> = self.buffer.drain(..13).collect();
            self.received.push(
                f.iter()
                    .map(|b| format!("{b:02X}"))
                    .collect::<Vec<_>>()
                    .join(" "),
            );
            let ppd = self.desc.pulses_per_degree.unwrap_or(10).max(1);
            let reply = match f[11] {
                0x2F => {
                    let value = |d: &[u8]| {
                        d.iter().fold(0u32, |a, b| {
                            a * 10 + u32::from(if *b >= 0x30 { b - 0x30 } else { *b })
                        })
                    };
                    let az = value(&f[1..5]) as f32 / f32::from(f[5].max(1)) - 360.0;
                    let el = value(&f[6..10]) as f32 / f32::from(f[10].max(1)) - 360.0;
                    self.set_target(az, el);
                    None
                }
                cmd @ (0x1F | 0x0F) => {
                    if cmd == 0x0F {
                        self.state.target_az = self.state.az;
                        self.state.target_el = self.state.el;
                    }
                    let digits = |angle: f32| {
                        let v = ((360.0 + angle) * f32::from(ppd)).round() as u32;
                        let d = format!("{v:04}").into_bytes();
                        if self.raw_digits {
                            d.iter().map(|c| c - b'0').collect::<Vec<u8>>()
                        } else {
                            d
                        }
                    };
                    let mut r = vec![0x57];
                    r.extend(digits(self.state.az));
                    r.push(ppd);
                    r.extend(digits(self.state.el));
                    r.push(ppd);
                    r.push(0x20);
                    Some(r)
                }
                _ => None,
            };
            if let (Some(r), false) = (reply, self.silent) {
                out.extend(r);
            }
        }
    }

    // [@ANCHOR: radioctl_station_vrot_easycomm]
    /// One Easycomm line of space-separated words: `AZaaa.a` and `ELeee.e` set (together, one
    /// move), a bare `AZ` or `EL` reads (the answer is `AZaaa.a ELeee.e`, one line), `SA` and `SE`
    /// stop an axis, `UP`/`DN`/`XXX` words (Easycomm I's radio fields) are skipped. A target
    /// outside the travel is refused with an `AL` alarm line, as a controller raises one.
    fn easycomm(&mut self, text: &str) -> Vec<u8> {
        let (mut az, mut el) = (None, None);
        let (mut ask_az, mut ask_el) = (false, false);
        for word in text.split_whitespace() {
            if let Some(v) = word.strip_prefix("AZ") {
                match v.parse::<f32>() {
                    Ok(n) => az = Some(n),
                    Err(_) => ask_az = v.is_empty(),
                }
            } else if let Some(v) = word.strip_prefix("EL") {
                match v.parse::<f32>() {
                    Ok(n) => el = Some(n),
                    Err(_) => ask_el = v.is_empty(),
                }
            } else if word == "SA" {
                self.state.target_az = self.state.az;
            } else if word == "SE" {
                self.state.target_el = self.state.el;
            }
        }
        if az.is_some() || el.is_some() {
            let (a, e) = (
                az.unwrap_or(self.state.target_az),
                el.unwrap_or(self.state.target_el),
            );
            if !self.set_target(a, e) {
                return b"ALout of range\n".to_vec();
            }
        }
        let mut reply = Vec::new();
        if ask_az {
            reply.push(format!("AZ{:.1}", self.state.az));
        }
        if ask_el {
            reply.push(format!("EL{:.1}", self.state.el));
        }
        if reply.is_empty() {
            Vec::new()
        } else {
            format!("{}\n", reply.join(" ")).into_bytes()
        }
    }

    // [@ANCHOR: radioctl_station_vrot_gs232]
    /// One GS-232 command (CR-terminated, already trimmed): `Waaa eee`, `C2`, `S`. A command it
    /// does not know gets `?>`, as the real controller answers.
    fn gs232(&mut self, text: &str) -> Vec<u8> {
        if let Some(args) = text.strip_prefix('W') {
            let mut words = args.split_whitespace();
            let az = words.next().and_then(|w| w.parse::<f32>().ok());
            let el = words.next().and_then(|w| w.parse::<f32>().ok());
            return match (az, el) {
                (Some(az), Some(el)) if self.set_target(az, el) => Vec::new(),
                _ => b"?>\r\n".to_vec(),
            };
        }
        if let Some(level) = text.strip_prefix('X') {
            return match level.parse::<u8>() {
                Ok(l) if (1..=self.desc.speed_levels).contains(&l) => {
                    self.speed = l;
                    Vec::new()
                }
                _ => b"?>\r\n".to_vec(),
            };
        }
        match text {
            "C2" => format!(
                "+0{:03}+0{:03}\r\n",
                self.state.az.round() as i32,
                self.state.el.round() as i32
            )
            .into_bytes(),
            "S" => {
                self.state.target_az = self.state.az;
                self.state.target_el = self.state.el;
                Vec::new()
            }
            _ => b"?>\r\n".to_vec(),
        }
    }
}

// [@ANCHOR: radioctl_station_vrot_lock]
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// [@ANCHOR: radioctl_station_virtual_rotator_virtual_rotator_control]
/// Control of a served virtual rotator.
#[derive(Clone)]
pub struct VirtualRotatorControl {
    rotator: Arc<Mutex<VirtualRotator>>,
    epoch: Instant,
    /// The listener task, taken by the first [`VirtualRotatorControl::stop`].
    task: Arc<Mutex<Option<JoinHandle<()>>>>,
    address: Option<SocketAddr>,
}

impl VirtualRotatorControl {
    // [@ANCHOR: radioctl_station_vrot_control_state]
    /// Where the rotator is and is going.
    pub fn state(&self) -> RotatorState {
        lock(&self.rotator).state(self.epoch.elapsed())
    }

    // [@ANCHOR: radioctl_station_vrot_control_received]
    /// Every command line received.
    pub fn received(&self) -> Vec<String> {
        lock(&self.rotator).received().to_vec()
    }

    // [@ANCHOR: radioctl_station_vrot_control_set_stuck]
    /// Makes the rotator stuck (or frees it).
    pub fn set_stuck(&self, stuck: bool) {
        let mut g = lock(&self.rotator);
        g.advance(self.epoch.elapsed());
        g.stuck = stuck;
    }

    // [@ANCHOR: radioctl_station_vrot_control_address]
    /// The socket the rotator is served on, if the listener could report it.
    pub fn address(&self) -> Option<SocketAddr> {
        self.address
    }

    // [@ANCHOR: radioctl_station_vrot_control_stop]
    /// Stops the listener task and drops the client connection it holds, so the port is closed
    /// and nothing of the served rotator keeps running. The rotator's state stays readable
    /// through the control. A second call (on this or a clone) does nothing.
    pub async fn stop(&self) {
        let task = lock(&self.task).take();
        if let Some(task) = task {
            task.abort();
            let _ = task.await;
        }
    }

    // [@ANCHOR: radioctl_station_vrot_control_set_silent]
    /// Makes the rotator silent (or lets it answer).
    pub fn set_silent(&self, silent: bool) {
        lock(&self.rotator).silent = silent;
    }
}

// [@ANCHOR: radioctl_station_vrot_serve]
/// Serves `rotator` on `listener` from a task on `runtime`; one client at a time, a new
/// connection replaces the old one. The task ends with [`VirtualRotatorControl::stop`].
pub fn serve_virtual_rotator(
    runtime: &Handle,
    listener: TcpListener,
    rotator: VirtualRotator,
) -> VirtualRotatorControl {
    let control = VirtualRotatorControl {
        rotator: Arc::new(Mutex::new(rotator)),
        epoch: Instant::now(),
        task: Arc::new(Mutex::new(None)),
        address: listener.local_addr().ok(),
    };
    let shared = control.clone();
    let task = runtime.spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let _ = stream.set_nodelay(true);
            let mut buffer = [0u8; 256];
            while let Ok(n) = stream.read(&mut buffer).await {
                if n == 0 {
                    break;
                }
                let reply = lock(&shared.rotator)
                    .feed(buffer.get(..n).unwrap_or(&[]), shared.epoch.elapsed());
                if !reply.is_empty() && stream.write_all(&reply).await.is_err() {
                    break;
                }
            }
        }
    });
    *lock(&control.task) = Some(task);
    control
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rot(id: &str) -> VirtualRotator {
        VirtualRotator::new(
            RotatorDescription::builtin()
                .into_iter()
                .find(|d| d.id == id)
                .unwrap(),
        )
    }

    // Tests [@ANCHOR: radioctl_station_vrot_new]
    // Tests [@ANCHOR: radioctl_station_vrot_advance]
    // Tests [@ANCHOR: radioctl_station_vrot_step]
    // Tests [@ANCHOR: radioctl_station_vrot_state]
    // Tests [@ANCHOR: radioctl_station_vrot_set_target]
    // Tests [@ANCHOR: radioctl_station_vrot_feed]
    // Tests [@ANCHOR: radioctl_station_vrot_received]
    // Tests [@ANCHOR: radioctl_station_vrot_rotctld]
    // Tests [@ANCHOR: radioctl_station_vrot_speed]
    #[test]
    fn a_gs232_takes_x1_to_x4_and_one_without_levels_does_not() {
        let mut b = VirtualRotator::new(
            RotatorDescription::builtin()
                .into_iter()
                .find(|d| d.id == "yaesu-g-5500-gs232b")
                .unwrap(),
        );
        assert_eq!(b.speed(), 0);
        assert!(b.feed(b"X3\r", Duration::ZERO).is_empty());
        assert_eq!(b.speed(), 3);
        assert_eq!(b.feed(b"X5\r", Duration::ZERO), b"?>\r\n");
        assert_eq!(b.speed(), 3);
        let mut d = RotatorDescription::builtin()
            .into_iter()
            .find(|d| d.id == "yaesu-g-450-gs232a")
            .unwrap();
        let mut a = VirtualRotator::new(d.clone());
        assert!(a.feed(b"X1\r", Duration::ZERO).is_empty());
        d.speed_levels = 0;
        let mut none = VirtualRotator::new(d);
        assert_eq!(none.feed(b"X1\r", Duration::ZERO), b"?>\r\n");
    }

    #[test]
    fn it_slews_at_the_description_rate_and_refuses_what_is_out_of_travel() {
        let mut r = rot("generic-rotctld"); // 3 degrees per second
        let t = Duration::from_secs;
        assert_eq!(r.feed(b"P 90 30\n", t(0)), b"RPRT 0\n");
        assert_eq!(r.state(t(10)).az, 30.0);
        assert_eq!(r.state(t(10)).el, 30.0);
        assert_eq!(r.state(t(30)).az, 90.0);
        assert_eq!(r.feed(b"p\n", t(30)), b"90.000000\n30.000000\n");
        assert_eq!(r.feed(b"P 400 0\n", t(30)), b"RPRT -1\n");
        assert_eq!(r.feed(b"P x y\n", t(30)), b"RPRT -8\n");
        assert_eq!(r.feed(b"Z\n", t(30)), b"RPRT -4\n");
        assert_eq!(r.feed(b"K\n", t(30)), b"RPRT -11\n"); // no park position
        assert_eq!(r.feed(b"P 10 0\nS\n", t(30)), b"RPRT 0\nRPRT 0\n");
        assert_eq!(r.state(t(60)).az, 90.0, "stop froze it where it was");
        assert_eq!(r.received().len(), 8);
        // Time never runs backwards.
        assert_eq!(r.state(t(1)).az, 90.0);
    }

    // Tests [@ANCHOR: radioctl_station_vrot_easycomm]
    #[test]
    fn it_speaks_easycomm() {
        let mut r = rot("easycomm2-azel");
        let t = Duration::from_secs;
        assert_eq!(r.feed(b"AZ90.0 EL30.0\n", t(0)), b"");
        assert_eq!(r.state(t(0)).target_az, 90.0);
        assert_eq!(r.feed(b"AZ EL\n", t(1000)), b"AZ90.0 EL30.0\n");
        assert_eq!(r.feed(b"AZ\n", t(1000)), b"AZ90.0\n");
        assert_eq!(r.feed(b"AZ400.0 EL0.0\n", t(1000)), b"ALout of range\n");
        assert_eq!(r.feed(b"AZ10.0 EL0.0\nSA SE\n", t(1000)), b"");
        assert_eq!(r.state(t(2000)).az, 90.0, "stop froze it");
        assert_eq!(r.feed(b"UP000 XXX\n", t(2000)), b"");
    }

    // Tests [@ANCHOR: radioctl_station_vrot_dcu]
    #[test]
    fn it_speaks_dcu() {
        let mut r = rot("hygain-dcu3");
        let t = Duration::from_secs;
        assert_eq!(r.feed(b"AP1090;", t(0)), b"");
        assert_eq!(r.state(t(0)).target_az, 0.0, "AP1 alone moves nothing");
        assert_eq!(r.feed(b"AM1;", t(0)), b"");
        assert_eq!(r.state(t(0)).target_az, 90.0);
        assert_eq!(r.state(t(10)).az, 15.0);
        assert_eq!(r.feed(b"AS1;", t(10)), b"");
        assert_eq!(r.state(t(100)).az, 15.0, "stop froze it");
        r.feed(b"AP1999;AM1;", t(100));
        assert_eq!(r.state(t(100)).target_az, 15.0, "out of travel is ignored");
        assert_eq!(r.received().len(), 5);
    }

    // Tests [@ANCHOR: radioctl_station_vrot_rot2prog]
    // Tests [@ANCHOR: radioctl_station_virtual_rotator_rotator_state]
    #[test]
    fn it_speaks_rot2prog() {
        let mut r = rot("spid-rot2prog");
        let t = Duration::from_secs;
        let set = [
            0x57, b'3', b'6', b'5', b'5', 10, b'3', b'7', b'0', b'0', 10, 0x2F, 0x20,
        ];
        let status = [0x57, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x1F, 0x20];
        assert_eq!(r.feed(&set[..7], t(0)), b"", "half a frame waits");
        assert_eq!(r.feed(&set[7..], t(0)), b"");
        assert_eq!(r.state(t(0)).target_az, 5.5);
        // Status after the slew: 5.5 and 10.0, plain digit bytes.
        let reply = r.feed(&status, t(1000));
        assert_eq!(reply, [0x57, 3, 6, 5, 5, 10, 3, 7, 0, 0, 10, 0x20]);
        r.raw_digits = false;
        assert_eq!(
            r.feed(&[0xFF, 0xFF], t(1000)),
            b"",
            "junk before W is dropped"
        );
        assert_eq!(&r.feed(&status, t(1000))[1..5], b"3655");
        // Stop freezes; an out-of-travel set is ignored.
        let far = [
            0x57, b'9', b'9', b'9', b'9', 10, b'3', b'6', b'0', b'0', 10, 0x2F, 0x20,
        ];
        r.feed(&far, t(1000));
        assert_eq!(r.state(t(1000)).target_az, 5.5);
        assert_eq!(r.received().len(), 4);
    }

    // Tests [@ANCHOR: radioctl_station_vrot_gs232]
    #[test]
    fn it_speaks_gs232() {
        let mut r = rot("yaesu-g-5500-gs232b");
        let t = Duration::from_secs;
        assert!(r.feed(b"W090 045\r", t(0)).is_empty());
        assert_eq!(r.feed(b"C2\r", t(0)), b"+0000+0000\r\n");
        assert_eq!(r.feed(b"C2\r", t(10)), b"+0020+0020\r\n");
        assert_eq!(r.feed(b"W500 000\r", t(10)), b"?>\r\n");
        assert_eq!(r.feed(b"Q\r", t(10)), b"?>\r\n");
        assert!(r.feed(b"S\r", t(10)).is_empty());
        assert_eq!(r.feed(b"C2\r", t(60)), b"+0020+0020\r\n");
        // Split across reads
        assert!(r.feed(b"C", t(60)).is_empty());
        assert_eq!(r.feed(b"2\r", t(60)), b"+0020+0020\r\n");
        // Stuck and silent
        r.stuck = true;
        r.feed(b"W100 000\r", t(60));
        assert_eq!(r.state(t(120)).az, 20.0);
        r.silent = true;
        assert!(r.feed(b"C2\r", t(120)).is_empty());
    }
}
