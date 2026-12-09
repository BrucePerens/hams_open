// SPDX-License-Identifier: AGPL-3.0-or-later
//! Building the rigs a configuration names: read the description, build its protocol engine, open
//! its transport, spawn the rig actor on the runtime the caller passes in. No runtime is created
//! here. A virtual rig is the same path with an in-memory transport, which is also what the tests
//! use. A TCP rig is a reconnecting network link (`radioctl_core::net::open_link`), raw or inside
//! the Kenwood TS-890S LAN session, whose password comes from the server's secret store at start
//! and is held only in the framing's `LanCredentials` (its `Debug` hides it). Nothing here is
//! verified against a real radio.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use radioctl_core::baud_probe::{probe, rates_text, ProbeResult, SerialProbePort};
use radioctl_core::capability::Capability;
use radioctl_core::description::{Family, RigDescription};
use radioctl_core::engine::{ProtocolEngine, Request};
use radioctl_core::error::RigError;
use radioctl_core::net::{open_link, Framing, NetConfig, NetMonitor, RawFraming};
use radioctl_core::op::Op;
use radioctl_core::rig::{spawn, RigHandle, RigOptions, TransmitPermit};
use radioctl_core::rigfile;
use radioctl_core::serial::{open_serial, LineControl, PortTarget, SerialConfig, SerialMonitor};
use radioctl_core::usb_device::{FakeUsbBackend, UsbBackend};
use radioctl_core::usb_link::{open_usb, UsbConfig, UsbMonitor};
use radioctl_protocols::conformance::engine_for;
use radioctl_protocols::drt1::Drt1Twin;
use radioctl_protocols::io::{spawn_virtual_rig, VirtualRigControl};
use radioctl_protocols::kenwood_ts890_lan::{LanCredentials, Ts890LanFraming, KEEPALIVE_EVERY};
use radioctl_protocols::kenwood_ts990_lan::Ts990LanFraming;
use radioctl_protocols::radiod_io::{serve_radiod, RadiodControl, RadiodLink};
use radioctl_protocols::virtual_rig::VirtualRig;
use radioctl_station::homeassistant::{FileSecrets, SecretStore};
use tokio::io::AsyncReadExt;
use tokio::runtime::Handle;

use crate::config::{
    BaudSetting, RadiodTransport, RigConfig, ServerConfig, TcpFraming, TransportConfig,
};
use crate::service::{RigService, ServiceConfig};

/// The rate in the serial configuration the baud probe is handed; it replaces it at every open.
const PROBE_TEMPLATE_BAUD: u32 = 9600;

// [@ANCHOR: radioctl_d_rigs_boxed_engine]
/// A protocol engine behind a box, so one `spawn` serves every family.
struct BoxedEngine(Box<dyn ProtocolEngine>);

impl ProtocolEngine for BoxedEngine {
    fn description(&self) -> &RigDescription {
        self.0.description()
    }

    // [@ANCHOR: radioctld_rigs_boxed_encode]
    fn encode(&mut self, op: &Op) -> Result<Request, RigError> {
        self.0.encode(op)
    }

    // [@ANCHOR: radioctld_rigs_boxed_feed]
    fn feed(&mut self, bytes: &[u8], now: Duration) -> Vec<radioctl_core::engine::Inbound> {
        self.0.feed(bytes, now)
    }

    // [@ANCHOR: radioctld_rigs_boxed_encode_lines]
    fn encode_lines(
        &mut self,
        op: &Op,
    ) -> Result<Option<Vec<radioctl_core::engine::LineStep>>, RigError> {
        self.0.encode_lines(op)
    }

    // [@ANCHOR: radioctld_rigs_boxed_link_restored]
    fn link_restored(&mut self) -> Vec<Request> {
        self.0.link_restored()
    }

    // [@ANCHOR: radioctld_rigs_boxed_open_requests]
    fn open_requests(&mut self) -> Vec<Request> {
        self.0.open_requests()
    }

    // [@ANCHOR: radioctld_rigs_boxed_set_line_baud]
    fn set_line_baud(&mut self, baud: u32) {
        self.0.set_line_baud(baud);
    }

    // [@ANCHOR: radioctld_rigs_boxed_encode_stages]
    fn encode_stages(
        &mut self,
        op: &Op,
    ) -> Result<Option<Vec<radioctl_core::engine::Stage>>, RigError> {
        self.0.encode_stages(op)
    }
}

// [@ANCHOR: radioctl_d_rigs_built_rig]
/// A rig that is up: its service, and the control of its virtual stand-in if it is one.
pub struct BuiltRig {
    /// The service clients talk to.
    pub service: Arc<RigService>,
    /// Control of the virtual rig behind the service (state, front panel), for virtual rigs.
    pub virtual_control: Option<VirtualRigControl>,
    /// The serial port's control lines, status and counters, for serial rigs. Kept for the life
    /// of the rig: the actor's link watch and the keyer's lines depend on it.
    pub serial_link: Option<SerialMonitor>,
    /// The network link's status and counters, for TCP rigs.
    pub net_link: Option<NetMonitor>,
    /// The USB link's status and counters, for USB rigs (virtual USB rigs included).
    pub usb_link: Option<UsbMonitor>,
    /// What the baud probe found, when the configuration asked for one (`baud = "auto"` or
    /// `baud_probe`); `None` for a fixed rate, which is the default.
    pub baud_probe: Option<ProbeResult>,
    /// The `radiod` channel's audio queue, counters and front-end status, for radiod rigs.
    pub radiod: Option<RadiodControl>,
}

// [@ANCHOR: radioctld_rigs_tcp_framing]
/// The framing of a TCP rig and the silence limit that goes with it. For the TS-890S LAN
/// session the password is read now from the secret store named by `server.secrets_dir` (the
/// file must be the owner's alone); the error for a missing or unreadable secret names the
/// secret, never a value. Without an `idle_timeout` of its own, the session's limit is three
/// keep-alive intervals (the radio itself hangs up after 10 s of silence); a raw stream has none.
pub fn tcp_framing(
    rig: &RigConfig,
    server: &ServerConfig,
    framing: &TcpFraming,
    idle_timeout: Option<Duration>,
) -> Result<(Box<dyn Framing>, Option<Duration>), String> {
    match framing {
        TcpFraming::Raw => Ok((Box::new(RawFraming), idle_timeout)),
        TcpFraming::Ts890Lan {
            account,
            administrator,
            password_secret,
        } => {
            let dir = server.secrets_dir.as_ref().ok_or_else(|| {
                format!(
                    "rig {}: the ts890-lan framing needs server.secrets_dir",
                    rig.name
                )
            })?;
            let password = FileSecrets::new(dir)
                .secret(password_secret)
                .map_err(|e| format!("rig {}: secret {password_secret}: {}", rig.name, e.detail))?;
            let credentials = LanCredentials::new(*administrator, account, password.expose())
                .map_err(|e| {
                    format!(
                        "rig {}: LAN account {account:?} or its password cannot be sent: {}",
                        rig.name, e.detail
                    )
                })?;
            Ok((
                Box::new(Ts890LanFraming::new(credentials)),
                Some(idle_timeout.unwrap_or(KEEPALIVE_EVERY * 3)),
            ))
        }
        TcpFraming::Ts990Lan {
            account,
            password_secret,
        } => {
            let dir = server.secrets_dir.as_ref().ok_or_else(|| {
                format!(
                    "rig {}: the ts990-lan framing needs server.secrets_dir",
                    rig.name
                )
            })?;
            let password = FileSecrets::new(dir)
                .secret(password_secret)
                .map_err(|e| format!("rig {}: secret {password_secret}: {}", rig.name, e.detail))?;
            let framing = Ts990LanFraming::new(account, password.expose()).map_err(|e| {
                format!(
                    "rig {}: LAN account {account:?} or its password cannot be sent: {}",
                    rig.name, e.detail
                )
            })?;
            Ok((
                Box::new(framing),
                Some(
                    idle_timeout
                        .unwrap_or(radioctl_protocols::kenwood_ts990_lan::KEEPALIVE_EVERY * 3),
                ),
            ))
        }
    }
}

// [@ANCHOR: radioctld_rigs_load_description]
/// Reads and validates a rig description file.
pub fn load_description(path: &Path) -> Result<RigDescription, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    rigfile::parse(&text)
        .map(|loaded| loaded.description)
        .map_err(|e| format!("{}: {e}", path.display()))
}

// [@ANCHOR: radioctld_rigs_service_config]
/// The per-rig service settings from the configuration.
pub fn service_config(rig: &RigConfig, server: &ServerConfig) -> ServiceConfig {
    ServiceConfig {
        vfo_mode: rig.vfo_mode,
        cache_max_age: server.cache_max_age,
        request_timeout: server.request_timeout,
        hamlib_model: rig.hamlib_model,
        rx_low_hz: rig.rx_low_hz,
        rx_high_hz: rig.rx_high_hz,
        tx_power_mw: rig.tx_power_mw,
    }
}

// [@ANCHOR: radioctld_rigs_build_rig]
/// Brings up one rig on `runtime`: engine, transport, actor, service. The radio is sent an unkey
/// first (a killed predecessor may have left it keyed). The transmit gate is opened only when the
/// configuration says `transmit = true`.
pub async fn build_rig(
    runtime: &Handle,
    rig: &RigConfig,
    description: RigDescription,
    server: &ServerConfig,
    options: RigOptions,
) -> Result<BuiltRig, String> {
    let mut engine =
        BoxedEngine(engine_for(&description).map_err(|e| format!("{}: {e}", rig.name))?);
    let mut options = options;
    if let Some(limit) = rig.max_transmit {
        options.max_transmit = limit;
    }
    let fail = |e: RigError| format!("rig {}: {e}", rig.name);
    let mut virtual_control = None;
    let mut serial_link = None;
    let mut net_link = None;
    let mut usb_link = None;
    let mut baud_probe = None;
    let mut radiod = None;
    let handle: RigHandle = match &rig.transport {
        TransportConfig::Radiod(t) => {
            if description.family != Family::Radiod {
                return Err(format!(
                    "rig {}: transport radiod needs a radiod-channel description, {} is not one",
                    rig.name, description.id
                ));
            }
            let (stream, control) =
                serve_radiod(runtime, radiod_link(t, &description)).map_err(fail)?;
            radiod = Some(control);
            spawn(runtime, engine, stream, options).map_err(fail)?
        }
        // A virtual USB board is its twin behind the fake bus: the same link, frames and engine
        // as a real one, with no USB device.
        TransportConfig::Virtual { .. } if description.family == Family::UsbDevice => {
            let twin = radioctl_protocols::usb_family::twin_for(&description).map_err(fail)?;
            let target = radioctl_protocols::usb_family::target_for(&description).map_err(fail)?;
            let backend: Arc<dyn UsbBackend> = Arc::new(FakeUsbBackend::new(twin));
            let (handle, monitor) =
                start_usb_rig(runtime, engine, backend, UsbConfig::new(target), options)
                    .await
                    .map_err(fail)?;
            usb_link = Some(monitor);
            handle
        }
        TransportConfig::Usb {
            vid,
            pid,
            serial,
            transfer_timeout,
            firmware_dir,
        } => {
            if description.family != Family::UsbDevice {
                return Err(format!(
                    "rig {}: transport usb needs a usb-device description, {} is not one",
                    rig.name, description.id
                ));
            }
            let mut target =
                radioctl_protocols::usb_family::target_for(&description).map_err(fail)?;
            target.vendor_id = vid.unwrap_or(target.vendor_id);
            target.product_id = pid.unwrap_or(target.product_id);
            target.serial = serial.clone();
            let mut usb = UsbConfig::new(target);
            usb.transfer_timeout = *transfer_timeout;
            // A board that needs the user's own firmware (the Perseus) is opened through its
            // loader, which finds the files here; any other board is opened directly.
            let env_dir = std::env::var("RADIOCTL_PERSEUS_FIRMWARE_DIR").ok();
            let home = std::env::var("HOME").ok();
            let backend = radioctl_protocols::usb_family::backend_for(
                &description,
                real_usb_backend().map_err(fail)?,
                firmware_dir.as_deref(),
                env_dir.as_deref(),
                home.as_deref(),
                true,
            )
            .map_err(fail)?;
            // One attempt at start, as for a serial port: a board that is not plugged in, or
            // cannot be opened (a missing udev rule, a missing firmware file), stops the daemon
            // from starting. After that the link reopens it without limit; the actor marks the
            // link down meanwhile and unkeys the rig when it is back (RigOptions::link_watch).
            let (handle, monitor) = start_usb_rig(runtime, engine, backend, usb, options)
                .await
                .map_err(fail)?;
            usb_link = Some(monitor);
            handle
        }
        // A virtual DRT1 has no byte stream: its twin is the control lines the actor drives, and
        // the byte transport is a stream nothing ever writes to.
        TransportConfig::Virtual { .. } if is_line_driven(&description) => {
            let twin = Drt1Twin::new(&description).map_err(fail)?;
            options.control_lines = Some(Arc::new(twin));
            let (stream, mut idle) = tokio::io::duplex(64);
            runtime.spawn(async move {
                // Ends when the actor drops its end.
                let mut sink = [0u8; 64];
                while idle.read(&mut sink).await.is_ok_and(|n| n > 0) {}
            });
            spawn(runtime, engine, stream, options).map_err(fail)?
        }
        TransportConfig::Virtual { reply_delay } => {
            let virtual_rig = VirtualRig::from_description(&description).map_err(fail)?;
            let (stream, control) = spawn_virtual_rig(runtime, virtual_rig, *reply_delay);
            virtual_control = Some(control);
            spawn(runtime, engine, stream, options).map_err(fail)?
        }
        TransportConfig::Serial {
            target,
            baud,
            lines,
        } => {
            let rate = match baud {
                BaudSetting::Fixed(rate) => *rate,
                BaudSetting::Probe(rates) => {
                    // The probe opens the port at each rate with the same line handling as the
                    // real link, sends the engine's own frequency read (a throwaway engine, so
                    // the one the actor gets starts clean), and stops at the first answer. It
                    // runs before the actor exists: the start-up unkey pass below still runs,
                    // at the rate found.
                    let mut probe_engine =
                        engine_for(&description).map_err(|e| format!("{}: {e}", rig.name))?;
                    // The template's rate is replaced at every open.
                    let template = serial_config(target, PROBE_TEMPLATE_BAUD, *lines, &description);
                    let mut port = SerialProbePort::new(runtime.clone(), template);
                    let found = probe(&mut port, &mut probe_engine, rates)
                        .await
                        .map_err(|e| format!("rig {}: baud probe: {e}", rig.name))?;
                    eprintln!(
                        "radioctld: rig {}: baud probe chose {} (tried {})",
                        rig.name,
                        found.baud,
                        rates_text(&found.tried)
                    );
                    let rate = found.baud;
                    baud_probe = Some(found);
                    rate
                }
            };
            engine.set_line_baud(rate);
            let serial = serial_config(target, rate, *lines, &description);
            let link = open_serial(runtime, serial).await.map_err(fail)?;
            // The actor watches the port: a port loss takes the link down, a reopen unkeys the
            // rig before any other command (RigOptions::link_watch). The control lines and
            // the status stay with the service so the link object is never dropped early.
            options.link_watch = Some(link.watch());
            // The lines serve a rig whose commands are control-line sequences (SAT-Schneider
            // DRT1); every other engine never asks for them.
            options.control_lines = Some(Arc::new(link.control.clone()));
            let (transport, serial) = link.into_parts();
            serial_link = Some(serial);
            spawn(runtime, engine, transport, options).map_err(fail)?
        }
        TransportConfig::Tcp {
            address,
            framing,
            idle_timeout,
        } => {
            let (framing, idle_timeout) = tcp_framing(rig, server, framing, *idle_timeout)?;
            let mut net = NetConfig::new(address.clone());
            net.first_attempts = 1;
            net.idle_timeout = idle_timeout;
            // One attempt at start, as for a serial port: a radio that cannot be reached, or
            // refuses the login, stops the daemon from starting. After that the link reconnects
            // without limit; the actor watches it, marks the link down meanwhile and unkeys the
            // rig when it is back (RigOptions::link_watch).
            let link = open_link(runtime, net, framing).await.map_err(fail)?;
            options.link_watch = Some(link.watch());
            let (transport, monitor) = link.into_parts();
            net_link = Some(monitor);
            spawn(runtime, engine, transport, options).map_err(fail)?
        }
    };
    // The unkey pass: a process that was killed while it had the radio keyed leaves it keyed
    // (nothing else would unkey it until its own time-out, or this actor's watchdog after a poll
    // sees it). Unkeying is always allowed and needs no gate, so every start begins with one. A
    // radio that cannot be unkeyed is not served: the failure is the first sign of a wrong
    // address or baud rate, and it may be keyed.
    if handle.capabilities().has(Capability::SetPtt) {
        handle.set_ptt(false).await.map_err(|e| {
            format!(
                "rig {}: the startup unkey failed, the radio may be keyed: {e}",
                rig.name
            )
        })?;
    }
    if rig.transmit {
        handle.open_transmit_gate(TransmitPermit::new(format!(
            "radioctld config: rig {} transmit = true",
            rig.name
        )));
    }
    let service = Arc::new(RigService::new(
        handle,
        description,
        service_config(rig, server),
    ));
    Ok(BuiltRig {
        service,
        virtual_control,
        serial_link,
        net_link,
        usb_link,
        baud_probe,
        radiod,
    })
}

// [@ANCHOR: radioctld_rigs_radiod_channel_description]
/// The shipped `radiod-channel` description (`rigs/radiod-channel.toml`), built in, so a program that
/// embeds radioctld (the hams.com relay) can serve a `radiod` channel with no rigs directory. The file
/// is parsed exactly as `load_description` parses it; it grants no transmit capability.
pub fn radiod_channel_description() -> Result<RigDescription, String> {
    radioctl_core::rigfile::parse(include_str!("../../../rigs/radiod-channel.toml"))
        .map(|file| file.description)
        .map_err(|e| format!("the built-in radiod-channel description: {e}"))
}

// [@ANCHOR: radioctld_rigs_radiod_link]
/// The bridge settings for a `radiod` transport: the configured groups, channel, lifetime, refresh
/// and frequency limits, the description's starting frequency and mode.
pub fn radiod_link(t: &RadiodTransport, description: &RigDescription) -> RadiodLink {
    let mut link = RadiodLink::new(t.status_group, t.data_group, t.ssrc);
    link.status_port = t.status_port;
    link.data_port = t.data_port;
    link.iface = t.iface;
    link.lifetime_frames = t.lifetime_frames;
    link.refresh = t.refresh;
    link.policy.min_hz = t.min_hz as f64;
    link.policy.max_hz = t.max_hz as f64;
    link.frequency_hz = description.default_frequency.0;
    link.mode = description.default_mode;
    link
}

// [@ANCHOR: radioctld_rigs_start_usb_rig]
/// Opens the USB link through `backend` and starts the rig actor over it. The first open's error
/// (no board, no permission, a missing firmware file) is returned.
async fn start_usb_rig(
    runtime: &Handle,
    engine: BoxedEngine,
    backend: Arc<dyn UsbBackend>,
    usb: UsbConfig,
    mut options: RigOptions,
) -> Result<(RigHandle, UsbMonitor), RigError> {
    let link = open_usb(runtime, backend, usb).await?;
    options.link_watch = Some(link.watch());
    let (transport, monitor) = link.into_parts();
    let handle = spawn(runtime, engine, transport, options)?;
    Ok((handle, monitor))
}

// [@ANCHOR: radioctld_rigs_is_line_driven]
/// True for a rig whose commands are control-line sequences and not bytes (the SAT-Schneider DRT1).
fn is_line_driven(description: &RigDescription) -> bool {
    matches!(
        &description.vendor,
        Some(vendor) if vendor.protocol == radioctl_core::description::VendorProtocol::Drt1
    )
}

// [@ANCHOR: radioctld_rigs_real_usb_backend]
/// The libusb backend of a build with the `usb` feature.
#[cfg(feature = "usb")]
fn real_usb_backend() -> Result<Arc<dyn UsbBackend>, RigError> {
    Ok(Arc::new(radioctl_core::usb_libusb::LibusbBackend::new()?))
}

// [@ANCHOR: radioctld_rigs_real_usb_backend_missing]
/// A build without the `usb` feature cannot open a USB device; it says so rather than fail later.
#[cfg(not(feature = "usb"))]
fn real_usb_backend() -> Result<Arc<dyn UsbBackend>, RigError> {
    Err(RigError::new(
        radioctl_core::error::ErrorKind::Unsupported,
        "this radioctld was built without USB support (cargo feature `usb`, needs libusb-1.0)",
    ))
}

// [@ANCHOR: radioctld_rigs_serial_config]
/// The serial configuration of a rig at `baud`: the description's line settings (data bits, parity,
/// stop bits, flow; 8N1 when it states none), the configured line handling, one open attempt. The
/// probe and the real link use the same one, so the port is opened the same way.
fn serial_config(
    target: &PortTarget,
    baud: u32,
    lines: LineControl,
    description: &RigDescription,
) -> SerialConfig {
    let mut serial = SerialConfig::new(target.clone(), baud).with_description_line(description);
    serial.lines = lines;
    serial
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests [@ANCHOR: radioctld_rigs_radiod_channel_description]
    #[test]
    fn the_built_in_radiod_channel_is_the_shipped_file_and_cannot_transmit() {
        let path = format!(
            "{}/../../rigs/radiod-channel.toml",
            env!("CARGO_MANIFEST_DIR")
        );
        let built_in = radiod_channel_description().expect("the built-in description loads");
        assert_eq!(
            built_in,
            load_description(Path::new(&path)).expect("the shipped file")
        );
        assert_eq!(built_in.family, Family::Radiod);
        assert!(built_in.capabilities.iter().all(|c| !c.transmits()));
    }

    // Tests [@ANCHOR: radioctld_rigs_radiod_link]
    // Tests [@ANCHOR: radioctl_d_rigs_built_rig]
    #[test]
    fn a_radiod_transport_becomes_the_bridge_settings_with_the_descriptions_start() {
        let path = format!(
            "{}/../../rigs/radiod-channel.toml",
            env!("CARGO_MANIFEST_DIR")
        );
        let description = load_description(Path::new(&path)).expect("radiod-channel file");
        let t = RadiodTransport {
            status_group: std::net::Ipv4Addr::new(239, 88, 8, 1),
            status_port: 6006,
            data_group: std::net::Ipv4Addr::new(239, 88, 8, 2),
            data_port: 6004,
            iface: std::net::Ipv4Addr::LOCALHOST,
            ssrc: 7001,
            lifetime_frames: 1500,
            refresh: Duration::from_secs(5),
            min_hz: 15_000,
            max_hz: 30_456_000,
        };
        let link = radiod_link(&t, &description);
        assert_eq!(
            (link.status_group, link.status_port),
            (t.status_group, 6006)
        );
        assert_eq!((link.data_group, link.data_port), (t.data_group, 6004));
        assert_eq!(
            (link.ssrc, link.lifetime_frames, link.refresh),
            (7001, 1500, t.refresh)
        );
        assert_eq!(
            (link.policy.min_hz, link.policy.max_hz),
            (15_000.0, 30_456_000.0)
        );
        assert_eq!(link.frequency_hz, description.default_frequency.0);
        assert_eq!(link.mode, description.default_mode);
        assert!(link.validate().is_ok());
    }

    // Tests [@ANCHOR: radioctld_rigs_load_description]
    #[test]
    fn a_missing_or_broken_description_is_an_error_naming_the_file() {
        let err = load_description(Path::new("/nonexistent/rig.toml")).expect_err("missing");
        assert!(err.contains("/nonexistent/rig.toml"), "{err}");
    }

    // Tests [@ANCHOR: radioctld_rigs_boxed_open_requests]
    // Tests [@ANCHOR: radioctld_rigs_boxed_link_restored]
    // Tests [@ANCHOR: radioctld_rigs_boxed_encode_lines]
    // Tests [@ANCHOR: radioctl_d_rigs_boxed_engine]
    // Tests [@ANCHOR: radioctld_rigs_boxed_set_line_baud]
    // Tests [@ANCHOR: radioctld_rigs_boxed_encode_stages]
    #[test]
    fn the_daemons_boxed_engine_forwards_every_engine_hook() {
        let path = format!(
            "{}/../../rigs/icom-ic-pcr1000.toml",
            env!("CARGO_MANIFEST_DIR")
        );
        let description = load_description(Path::new(&path)).expect("PCR-1000 file");
        let mut pcr = BoxedEngine(engine_for(&description).expect("engine"));
        assert!(
            !pcr.open_requests().is_empty(),
            "the PCR power-on step must reach the actor through the daemon's wrapper"
        );
        assert!(!pcr.link_restored().is_empty());
        assert_eq!(
            pcr.encode_lines(&Op::GetFrequency(radioctl_core::units::Vfo::A))
                .expect("no line sequence"),
            None
        );
        // The line speed reaches a CI-V engine and sizes its power-on wake run (IC-9700 table).
        let path = format!(
            "{}/../../rigs/icom-ic-9700.toml",
            env!("CARGO_MANIFEST_DIR")
        );
        let description = load_description(Path::new(&path)).expect("IC-9700 file");
        let mut civ = BoxedEngine(engine_for(&description).expect("engine"));
        civ.set_line_baud(9600);
        let stages = civ
            .encode_stages(&Op::SetPowerState(true))
            .expect("power on")
            .expect("a timed stage");
        assert_eq!(
            stages[0].bytes.iter().take_while(|b| **b == 0xFE).count(),
            9
        );
    }

    fn perseus_description() -> RigDescription {
        let path = format!(
            "{}/../../rigs/microtelecom-perseus-usb.toml",
            env!("CARGO_MANIFEST_DIR")
        );
        load_description(Path::new(&path)).expect("Perseus file")
    }

    fn synthetic_dir(name: &str, with_fpga: bool) -> crate::testdir::TestDir {
        // Synthetic stand-ins for the user's files, nothing from Microtelecom.
        let dir = crate::testdir::TestDir::new(&format!("perseus-{name}"));
        std::fs::write(dir.join("fx2.hex"), ":0400000001020304F2\n:00000001FF\n").expect("hex");
        if with_fpga {
            std::fs::write(dir.join("fpga.rbs"), [9u8, 8, 7]).expect("rbs");
        }
        dir
    }

    // Tests [@ANCHOR: radioctld_rigs_start_usb_rig]
    // Tests [@ANCHOR: radioctl_usb_family_backend_for]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_perseus_is_loaded_from_the_firmware_directory_then_tuned_and_never_keyed() {
        use radioctl_core::units::{Hz, Level, Vfo};
        use radioctl_protocols::perseus::VirtualPerseusBackend;
        let description = perseus_description();
        let board = VirtualPerseusBackend::new(false, 5, true);
        let dir = synthetic_dir("ok", true);
        let backend = radioctl_protocols::usb_family::backend_for(
            &description,
            Arc::new(board.clone()),
            Some(&*dir),
            None,
            None,
            false,
        )
        .expect("backend");
        let target = radioctl_protocols::usb_family::target_for(&description).expect("target");
        let engine = BoxedEngine(engine_for(&description).expect("engine"));
        let mut options = RigOptions::default();
        options.poll.enabled = false;
        let (rig, _monitor) = start_usb_rig(
            &Handle::current(),
            engine,
            backend,
            UsbConfig::new(target),
            options,
        )
        .await
        .expect("starts");
        assert!(
            board.state().firmware_running,
            "the user's firmware was loaded"
        );
        assert_eq!(board.state().fpga, vec![9, 8, 7]);
        rig.set_frequency(Vfo::A, Hz(7_100_000))
            .await
            .expect("tune");
        rig.execute(Op::SetLevel(Level::Attenuator, 10))
            .await
            .expect("att");
        assert!(
            rig.set_ptt(true).await.is_err(),
            "the transmit gate is closed"
        );
        assert!(board
            .state()
            .commands
            .iter()
            .all(|c| c.first() != Some(&0x05)));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_missing_perseus_file_stops_the_start_naming_the_path_and_the_default_directory() {
        use radioctl_protocols::perseus::VirtualPerseusBackend;
        let description = perseus_description();
        let target = radioctl_protocols::usb_family::target_for(&description).expect("target");
        let attempt = |backend: Arc<dyn UsbBackend>| {
            let engine = BoxedEngine(engine_for(&description).expect("engine"));
            let target = target.clone();
            async move {
                start_usb_rig(
                    &Handle::current(),
                    engine,
                    backend,
                    UsbConfig::new(target),
                    RigOptions::default(),
                )
                .await
                .map(|_| ())
                .expect_err("no file")
            }
        };
        let dir = synthetic_dir("nofpga", false);
        let backend = radioctl_protocols::usb_family::backend_for(
            &description,
            Arc::new(VirtualPerseusBackend::new(false, 5, true)),
            Some(&*dir),
            None,
            None,
            false,
        )
        .expect("backend");
        let why = attempt(backend).await.detail;
        assert!(
            why.contains(&dir.join("fpga.rbs").display().to_string()),
            "{why}"
        );
        // Neither the setting nor the environment: the user's default directory is named.
        let backend = radioctl_protocols::usb_family::backend_for(
            &description,
            Arc::new(VirtualPerseusBackend::new(false, 5, true)),
            None,
            None,
            Some("/home/nobody"),
            false,
        )
        .expect("backend");
        let why = attempt(backend).await.detail;
        assert!(
            why.contains(
                &std::path::Path::new("/home/nobody")
                    .join(".config/radioctl/firmware/perseus")
                    .join("fx2.hex")
                    .display()
                    .to_string()
            ),
            "{why}"
        );
        // The environment variable wins over the default.
        let backend = radioctl_protocols::usb_family::backend_for(
            &description,
            Arc::new(VirtualPerseusBackend::new(false, 5, true)),
            None,
            Some("/srv/perseus"),
            Some("/home/nobody"),
            false,
        )
        .expect("backend");
        assert!(attempt(backend).await.detail.contains(
            &std::path::Path::new("/srv/perseus")
                .join("fx2.hex")
                .display()
                .to_string()
        ));
        // No directory to look in at all.
        assert!(radioctl_protocols::usb_family::backend_for(
            &description,
            Arc::new(VirtualPerseusBackend::new(false, 5, true)),
            None,
            None,
            None,
            false
        )
        .is_err());
    }
}
