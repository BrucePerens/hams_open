// SPDX-License-Identifier: AGPL-3.0-or-later
//! Dish status, configuration and the snow-melt mode.

use crate::grpc::{self, Error};
use crate::wire::{self, fields, Value};
use serde_json::{json, Value as Json};
use std::time::Duration;

const HANDLE: &str = "/SpaceX.API.Device.Device/Handle";
// Request oneof field numbers (Request) and the matching Response fields.
const REQ_GET_STATUS: u32 = 1004;
const REQ_GET_HISTORY: u32 = 1007;
const REQ_SET_CONFIG: u32 = 2010;
const REQ_GET_CONFIG: u32 = 2011;
const RESP_SET_CONFIG: u32 = 2010;
const RESP_GET_CONFIG: u32 = 2011;
const RESP_GET_STATUS: u32 = 2004;
const RESP_GET_HISTORY: u32 = 2006;

/// DishAlerts field number and name.
const ALERTS: &[(u32, &str)] = &[
    (1, "motors_stuck"),
    (2, "thermal_shutdown"),
    (3, "thermal_throttle"),
    (4, "unexpected_location"),
    (5, "mast_not_near_vertical"),
    (6, "slow_ethernet_speeds"),
    (8, "install_pending"),
    (9, "is_heating"),
    (10, "power_supply_thermal_throttle"),
    (11, "is_power_save_idle"),
    (14, "dbf_telem_stale"),
    (16, "low_motor_current"),
    (17, "lower_signal_than_predicted"),
    (18, "slow_ethernet_speeds_100"),
    (19, "obstruction_map_reset"),
    (20, "dish_water_detected"),
    (21, "router_water_detected"),
    (22, "upsu_router_port_slow"),
    (23, "no_ethernet_link"),
];

/// DishOutage.Cause names.
const OUTAGE: &[&str] = &[
    "UNKNOWN",
    "BOOTING",
    "STOWED",
    "THERMAL_SHUTDOWN",
    "NO_SCHEDULE",
    "NO_SATS",
    "OBSTRUCTED",
    "NO_DOWNLINK",
    "NO_PINGS",
    "ACTUATOR_ACTIVITY",
    "CABLE_TEST",
    "SLEEPING",
    "?",
    "SKY_SEARCH",
    "INHIBIT_RF",
];

// [@ANCHOR: starlink_dish_struct_snow_melt]
/// DishConfig.SnowMeltMode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnowMelt {
    /// The dish decides (heats when it senses snow).
    Auto = 0,
    /// Heater always on.
    On = 1,
    /// Heater never on.
    Off = 2,
}

impl SnowMelt {
    // [@ANCHOR: starlink_dish_snow_melt_from_wire]
    fn from_wire(v: u64) -> Option<SnowMelt> {
        match v {
            0 => Some(SnowMelt::Auto),
            1 => Some(SnowMelt::On),
            2 => Some(SnowMelt::Off),
            _ => None,
        }
    }

    /// Name used in JSON and the CLI.
    // [@ANCHOR: starlink_dish_snow_melt_name]
    pub fn name(self) -> &'static str {
        match self {
            SnowMelt::Auto => "auto",
            SnowMelt::On => "on",
            SnowMelt::Off => "off",
        }
    }
}

// [@ANCHOR: starlink_dish_struct_config]
/// The settings the dish reports (DishConfig); an absent field is the proto default.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// Snow-melt heater mode (field 1).
    pub snow_melt: SnowMelt,
    /// Power-save mode enabled (field 6).
    pub power_save_mode: bool,
    /// Power-save start, minutes after midnight UTC (field 4).
    pub power_save_start_minutes: u32,
    /// Power-save duration in minutes (field 5).
    pub power_save_duration_minutes: u32,
}

impl Config {
    /// JSON form.
    pub fn to_json(&self) -> Json {
        json!({
            "snow_melt_mode": self.snow_melt.name(),
            "power_save_mode": self.power_save_mode,
            "power_save_start_minutes": self.power_save_start_minutes,
            "power_save_duration_minutes": self.power_save_duration_minutes,
        })
    }
}

// [@ANCHOR: starlink_dish_struct_status]
/// What `get_status` and the history say about the dish.
#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    /// Dish id (DeviceInfo.id).
    pub id: String,
    /// Hardware version, e.g. `rev3_proto2`.
    pub hardware_version: String,
    /// Software version.
    pub software_version: String,
    /// Seconds since the dish booted.
    pub uptime_s: u64,
    /// RF ready and no outage in progress.
    pub connected: bool,
    /// DishOutage.Cause name while an outage is in progress.
    pub outage: Option<&'static str>,
    /// Every alert and whether it is raised.
    pub alerts: Vec<(&'static str, bool)>,
    /// A patch of sky is blocked right now.
    pub currently_obstructed: bool,
    /// Fraction of the sky obstructed.
    pub fraction_obstructed: f32,
    /// Configuration the dish embeds in its status.
    pub config: Option<Config>,
    /// Latest dish power draw in watts (history), if the dish reports one.
    pub power_w: Option<f32>,
    /// Mean power draw in watts over the history window (15 minutes).
    pub power_avg_w: Option<f32>,
}

impl Status {
    /// Whether the named alert is raised.
    pub fn alert(&self, name: &str) -> bool {
        self.alerts.iter().any(|(n, on)| *n == name && *on)
    }

    /// JSON form (NaN and absent values become null).
    pub fn to_json(&self) -> Json {
        let alerts: serde_json::Map<String, Json> = self
            .alerts
            .iter()
            .map(|(n, on)| (n.to_string(), json!(on)))
            .collect();
        json!({
            "id": self.id,
            "hardware_version": self.hardware_version,
            "software_version": self.software_version,
            "uptime_s": self.uptime_s,
            "connected": self.connected,
            "outage": self.outage,
            "alerts": alerts,
            "currently_obstructed": self.currently_obstructed,
            "fraction_obstructed": finite(self.fraction_obstructed),
            "config": self.config.as_ref().map(Config::to_json),
            "power_w": self.power_w.and_then(finite),
            "power_avg_w": self.power_avg_w.and_then(finite),
        })
    }
}

fn finite(v: f32) -> Option<f32> {
    v.is_finite().then_some(v)
}

// [@ANCHOR: starlink_dish_reply_text]
fn text(v: &Value) -> String {
    match v {
        Value::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
        _ => String::new(),
    }
}

// [@ANCHOR: starlink_dish_reply_sub]
fn sub(msg: &[u8], num: u32) -> Result<Option<&[u8]>, Error> {
    let f = fields(msg).ok_or_else(|| Error::Protocol("bad message".into()))?;
    Ok(f.into_iter().find_map(|(n, v)| match v {
        Value::Bytes(b) if n == num => Some(b),
        _ => None,
    }))
}

/// Check `Response.status` and return the payload of the wanted response field.
// [@ANCHOR: starlink_dish_reply_payload]
fn payload(reply: &[u8], num: u32) -> Result<Vec<u8>, Error> {
    if let Some(st) = sub(reply, 2)? {
        let code = fields(st)
            .into_iter()
            .flatten()
            .find_map(|(n, v)| match v {
                Value::Varint(c) if n == 1 => Some(c),
                _ => None,
            })
            .unwrap_or(0);
        if code != 0 {
            let msg = fields(st)
                .into_iter()
                .flatten()
                .find(|(n, _)| *n == 2)
                .map(|(_, v)| text(&v))
                .unwrap_or_default();
            return Err(Error::Refused(format!("dish status {code}: {msg}")));
        }
    }
    Ok(sub(reply, num)?.map(<[u8]>::to_vec).unwrap_or_default())
}

/// A `Request` carrying one empty or filled sub-message.
// [@ANCHOR: starlink_dish_request]
fn request(field: u32, body: &[u8]) -> Vec<u8> {
    let mut r = Vec::new();
    wire::put_field_bytes(&mut r, field, body);
    r
}

// [@ANCHOR: starlink_dish_parse_config]
/// Decode a DishConfig message.
pub fn parse_config(b: &[u8]) -> Result<Config, Error> {
    let mut c = Config {
        snow_melt: SnowMelt::Auto,
        power_save_mode: false,
        power_save_start_minutes: 0,
        power_save_duration_minutes: 0,
    };
    for (n, v) in fields(b).ok_or_else(|| Error::Protocol("bad config".into()))? {
        if let Value::Varint(x) = v {
            match n {
                1 => c.snow_melt = SnowMelt::from_wire(x).unwrap_or(SnowMelt::Auto),
                4 => c.power_save_start_minutes = x as u32,
                5 => c.power_save_duration_minutes = x as u32,
                6 => c.power_save_mode = x != 0,
                _ => {}
            }
        }
    }
    Ok(c)
}

// [@ANCHOR: starlink_dish_parse_status]
/// Decode a DishGetStatusResponse message (history figures are filled in separately).
pub fn parse_status(b: &[u8]) -> Result<Status, Error> {
    let mut s = Status {
        id: String::new(),
        hardware_version: String::new(),
        software_version: String::new(),
        uptime_s: 0,
        connected: false,
        outage: None,
        alerts: ALERTS.iter().map(|(_, n)| (*n, false)).collect(),
        currently_obstructed: false,
        fraction_obstructed: 0.0,
        config: None,
        power_w: None,
        power_avg_w: None,
    };
    let mut rf_ready = false;
    for (n, v) in fields(b).ok_or_else(|| Error::Protocol("bad status".into()))? {
        let Value::Bytes(m) = v else { continue };
        match n {
            1 => {
                for (k, v) in fields(m).unwrap_or_default() {
                    match k {
                        1 => s.id = text(&v),
                        2 => s.hardware_version = text(&v),
                        3 => s.software_version = text(&v),
                        _ => {}
                    }
                }
            }
            2 => {
                for (k, v) in fields(m).unwrap_or_default() {
                    if let (1, Value::Varint(up)) = (k, v) {
                        s.uptime_s = up;
                    }
                }
            }
            1005 => {
                for (k, v) in fields(m).unwrap_or_default() {
                    if let Value::Varint(on) = v {
                        if let Some(a) = s
                            .alerts
                            .iter_mut()
                            .zip(ALERTS)
                            .find(|(_, (num, _))| *num == k)
                        {
                            a.0 .1 = on != 0;
                        }
                    }
                }
            }
            1014 => {
                let cause = fields(m)
                    .unwrap_or_default()
                    .into_iter()
                    .find_map(|(k, v)| match v {
                        Value::Varint(c) if k == 1 => Some(c as usize),
                        _ => None,
                    })
                    .unwrap_or(0);
                s.outage = Some(OUTAGE.get(cause).copied().unwrap_or("UNKNOWN"));
            }
            1004 => {
                for (k, v) in fields(m).unwrap_or_default() {
                    match (k, v) {
                        (5, Value::Varint(x)) => s.currently_obstructed = x != 0,
                        (1, v) => s.fraction_obstructed = v.as_f64().unwrap_or(0.0) as f32,
                        _ => {}
                    }
                }
            }
            1019 => {
                for (k, v) in fields(m).unwrap_or_default() {
                    if let (6, Value::Varint(x)) = (k, v) {
                        rf_ready = x != 0;
                    }
                }
            }
            2000 => s.config = Some(parse_config(m)?),
            _ => {}
        }
    }
    s.connected = rf_ready && s.outage.is_none();
    Ok(s)
}

// [@ANCHOR: starlink_dish_history_power]
/// Latest and mean power draw from a DishGetHistoryResponse: `current` counts samples taken, the
/// ring holds the last 900 (one per second), the newest at index `(current - 1) % len`.
pub fn history_power(b: &[u8]) -> Result<(Option<f32>, Option<f32>), Error> {
    let mut current = 0u64;
    let mut ring: &[u8] = &[];
    for (n, v) in fields(b).ok_or_else(|| Error::Protocol("bad history".into()))? {
        match (n, v) {
            (1, Value::Varint(c)) => current = c,
            (1012, Value::Bytes(r)) => ring = r,
            _ => {}
        }
    }
    let samples: Vec<f32> = ring
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    if samples.is_empty() || current == 0 {
        return Ok((None, None));
    }
    let latest = samples[((current - 1) % samples.len() as u64) as usize];
    let good: Vec<f32> = samples.iter().copied().filter(|x| x.is_finite()).collect();
    let mean = (!good.is_empty()).then(|| good.iter().sum::<f32>() / good.len() as f32);
    Ok((finite(latest), mean))
}

// [@ANCHOR: starlink_dish_snow_melt_request]
/// The exact `Request` that sets the snow-melt mode:
/// `Request{dish_set_config(2010): DishSetConfigRequest{dish_config(1): DishConfig{snow_melt_mode(1)=mode, apply_snow_melt_mode(1001)=true}}}`.
pub fn snow_melt_request(mode: SnowMelt) -> Vec<u8> {
    let mut cfg = Vec::new();
    wire::put_field_varint(&mut cfg, 1, mode as u64);
    wire::put_field_varint(&mut cfg, 1001, 1);
    let mut set = Vec::new();
    wire::put_field_bytes(&mut set, 1, &cfg);
    request(REQ_SET_CONFIG, &set)
}

// [@ANCHOR: starlink_dish_struct_dish]
/// One dish to talk to.
pub struct Dish {
    /// `host:port` of the dish gRPC endpoint.
    pub addr: String,
    /// Bound on each call.
    pub timeout: Duration,
}

impl Dish {
    /// The dish at its usual management address, 5 s timeout.
    pub fn new(addr: &str) -> Dish {
        Dish {
            addr: addr.to_string(),
            timeout: Duration::from_secs(5),
        }
    }

    // [@ANCHOR: starlink_dish_handle]
    async fn handle(&self, req: Vec<u8>, resp_field: u32) -> Result<Vec<u8>, Error> {
        let mut replies = grpc::call(&self.addr, HANDLE, &req, self.timeout).await?;
        if replies.len() != 1 {
            return Err(Error::Protocol(format!("{} replies", replies.len())));
        }
        payload(&replies.remove(0), resp_field)
    }

    /// `get_status`, plus the history power figures when the dish answers them.
    // [@ANCHOR: starlink_dish_status]
    pub async fn status(&self) -> Result<Status, Error> {
        let mut s = parse_status(
            &self
                .handle(request(REQ_GET_STATUS, &[]), RESP_GET_STATUS)
                .await?,
        )?;
        if let Ok(h) = self
            .handle(request(REQ_GET_HISTORY, &[]), RESP_GET_HISTORY)
            .await
        {
            if let Ok((latest, mean)) = history_power(&h) {
                s.power_w = latest;
                s.power_avg_w = mean;
            }
        }
        Ok(s)
    }

    /// `dish_get_config`.
    pub async fn config(&self) -> Result<Config, Error> {
        let body = self
            .handle(request(REQ_GET_CONFIG, &[]), RESP_GET_CONFIG)
            .await?;
        parse_config(sub(&body, 1)?.unwrap_or_default())
    }

    // [@ANCHOR: starlink_dish_set_snow_melt]
    /// Set the snow-melt mode. Refused unless a connected dish answers `get_status` first; the
    /// reply must echo the requested mode.
    pub async fn set_snow_melt(&self, mode: SnowMelt) -> Result<Config, Error> {
        let st = self.status().await?;
        if !st.connected {
            return Err(Error::Refused(format!(
                "dish not connected (outage {:?})",
                st.outage
            )));
        }
        let body = self
            .handle(snow_melt_request(mode), RESP_SET_CONFIG)
            .await?;
        let mut cfg = None;
        for (n, v) in fields(&body).ok_or_else(|| Error::Protocol("bad set reply".into()))? {
            match (n, v) {
                (1, Value::Bytes(c)) => cfg = Some(parse_config(c)?),
                (2, Value::Bytes(e)) if !e.is_empty() => {
                    return Err(Error::Refused(String::from_utf8_lossy(e).into_owned()))
                }
                _ => {}
            }
        }
        match cfg {
            Some(c) if c.snow_melt == mode => Ok(c),
            _ => Err(Error::Refused(
                "dish did not confirm the snow-melt mode".into(),
            )),
        }
    }
}
