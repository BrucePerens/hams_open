// SPDX-License-Identifier: AGPL-3.0-or-later
//! Settings, read from a JSON file. Every key is optional; the defaults are the pi5-1 station's.

use serde_json::Value;
use std::net::Ipv4Addr;
use std::path::PathBuf;

/// Which sideband a band's voice uses.
// [@ANCHOR: vcr_config_sideband]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sideband {
    /// Upper sideband (20 m and up).
    Usb,
    /// Lower sideband (160, 80 and 40 m).
    Lsb,
}

impl Sideband {
    /// `"usb"` or `"lsb"`.
    // [@ANCHOR: vcr_config_sideband_name]
    pub fn name(self) -> &'static str {
        match self {
            Sideband::Usb => "usb",
            Sideband::Lsb => "lsb",
        }
    }
}

/// One phone sub-band to watch.
// [@ANCHOR: vcr_config_band]
#[derive(Clone, Debug, PartialEq)]
pub struct Band {
    /// Name used in paths and sidecars, for example `20m`.
    pub name: String,
    /// Low edge, Hz.
    pub low_hz: f64,
    /// High edge, Hz.
    pub high_hz: f64,
    /// Voice sideband.
    pub sideband: Sideband,
}

/// One FT8 dial frequency to decode.
// [@ANCHOR: vcr_config_ft8_channel]
#[derive(Clone, Debug, PartialEq)]
pub struct Ft8Channel {
    /// Band name.
    pub band: String,
    /// USB dial frequency, Hz.
    pub dial_hz: f64,
}

/// Everything the recorder needs.
// [@ANCHOR: vcr_config_config]
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// `radiod` status group.
    pub status_group: Ipv4Addr,
    /// Status port.
    pub status_port: u16,
    /// `radiod` data group.
    pub data_group: Ipv4Addr,
    /// Data port.
    pub data_port: u16,
    /// First SSRC: spectrum channels are `base + band`, FT8 `base + 0x100 + i`, voice from `base + 0x1000`.
    pub ssrc_base: u32,
    /// Root of the recordings (`voice/<day>/<band>/...`, `ft8/<day>.jsonl`).
    pub out_dir: PathBuf,
    /// Site name written into sidecars.
    pub site: String,
    /// Receiver description written into sidecars.
    pub receiver: String,
    /// Sub-bands to watch.
    pub bands: Vec<Band>,
    /// FT8 channels.
    pub ft8: Vec<Ft8Channel>,
    /// Most voice channels open at once.
    pub max_voice_channels: usize,
    /// dB over the band's noise floor (peak hold, 100 Hz bins) that counts as signal.
    pub threshold_db: f32,
    /// Seconds a voice channel stays open after its signal was last seen.
    pub hang_s: f64,
    /// Longest segment file, seconds; a longer transmission period continues in the next file.
    pub max_segment_s: f64,
    /// Shorter segments are deleted.
    pub min_segment_s: f64,
    /// Below this much free space (GB) in `out_dir` no new voice segment is started.
    pub min_free_gb: f64,
    /// Compress finished segments with the `flac` program (WAV is kept if it fails).
    pub flac: bool,
    /// Seconds between spectrum passes over all bands.
    pub poll_interval_s: f64,
}

/// SSRCs used per role above `ssrc_base` (spectrum, FT8, and the voice range).
pub const SSRC_SPAN: u32 = 0x1_0000;
/// Offset of the FT8 channels from `ssrc_base`.
pub const FT8_OFFSET: u32 = 0x100;
/// Offset of the voice channels from `ssrc_base`.
pub const VOICE_OFFSET: u32 = 0x1000;

/// The default sub-bands: the US phone allocations (DX phone below them on 80 m included).
// [@ANCHOR: vcr_config_default_bands]
pub fn default_bands() -> Vec<Band> {
    let b = |name: &str, lo: f64, hi: f64, sideband| Band {
        name: name.into(),
        low_hz: lo,
        high_hz: hi,
        sideband,
    };
    vec![
        b("160m", 1_843_000.0, 2_000_000.0, Sideband::Lsb),
        b("80m", 3_600_000.0, 4_000_000.0, Sideband::Lsb),
        b("40m", 7_125_000.0, 7_300_000.0, Sideband::Lsb),
        b("20m", 14_150_000.0, 14_350_000.0, Sideband::Usb),
        b("17m", 18_110_000.0, 18_168_000.0, Sideband::Usb),
        b("15m", 21_200_000.0, 21_450_000.0, Sideband::Usb),
        b("12m", 24_930_000.0, 24_990_000.0, Sideband::Usb),
        b("10m", 28_300_000.0, 28_700_000.0, Sideband::Usb),
    ]
}

/// The default FT8 dial frequencies.
// [@ANCHOR: vcr_config_default_ft8]
pub fn default_ft8() -> Vec<Ft8Channel> {
    [
        ("160m", 1_840_000.0),
        ("80m", 3_573_000.0),
        ("40m", 7_074_000.0),
        ("30m", 10_136_000.0),
        ("20m", 14_074_000.0),
        ("17m", 18_100_000.0),
        ("15m", 21_074_000.0),
        ("12m", 24_915_000.0),
        ("10m", 28_074_000.0),
    ]
    .into_iter()
    .map(|(b, f)| Ft8Channel {
        band: b.into(),
        dial_hz: f,
    })
    .collect()
}

impl Default for Config {
    // [@ANCHOR: vcr_config_default]
    fn default() -> Self {
        Config {
            status_group: Ipv4Addr::new(239, 88, 8, 1),
            status_port: 5006,
            data_group: Ipv4Addr::new(239, 88, 8, 2),
            data_port: 5004,
            ssrc_base: 0xF100_0000,
            out_dir: PathBuf::from("/srv/corpus"),
            site: "pi5-1".into(),
            receiver: "RX-888 mk2, radiod".into(),
            bands: default_bands(),
            ft8: default_ft8(),
            max_voice_channels: 24,
            threshold_db: 10.0,
            hang_s: 20.0,
            max_segment_s: 120.0,
            min_segment_s: 2.0,
            min_free_gb: 50.0,
            flac: true,
            poll_interval_s: 2.0,
        }
    }
}

/// Reads a configuration from JSON, starting from the defaults. Unknown keys are refused (a typo must not
/// silently fall back to a default).
// [@ANCHOR: vcr_config_parse]
pub fn parse(v: &Value) -> Result<Config, String> {
    let mut c = Config::default();
    let o = v
        .as_object()
        .ok_or("the configuration must be a JSON object")?;
    let num = |k: &str, lo: f64, hi: f64| -> Result<f64, String> {
        let x = o[k].as_f64().ok_or(format!("{k} must be a number"))?;
        if !(lo..=hi).contains(&x) {
            return Err(format!("{k} {x} is outside {lo}..={hi}"));
        }
        Ok(x)
    };
    let group = |k: &str| -> Result<Ipv4Addr, String> {
        let g: Ipv4Addr = o[k]
            .as_str()
            .and_then(|s| s.parse().ok())
            .ok_or(format!("{k} must be an IPv4 address"))?;
        if !g.is_multicast() {
            return Err(format!("{k} {g} is not a multicast group"));
        }
        Ok(g)
    };
    for k in o.keys() {
        match k.as_str() {
            "status_group" => c.status_group = group(k)?,
            "data_group" => c.data_group = group(k)?,
            "status_port" => c.status_port = num(k, 1.0, 65_535.0)? as u16,
            "data_port" => c.data_port = num(k, 1.0, 65_535.0)? as u16,
            "ssrc_base" => {
                c.ssrc_base = num(k, 1.0, f64::from(u32::MAX - SSRC_SPAN))? as u32;
            }
            "out_dir" => {
                let p = PathBuf::from(o[k].as_str().ok_or("out_dir must be a path")?);
                if !p.is_absolute() {
                    return Err(format!("out_dir {p:?} must be absolute"));
                }
                c.out_dir = p;
            }
            "site" => c.site = o[k].as_str().ok_or("site must be text")?.into(),
            "receiver" => c.receiver = o[k].as_str().ok_or("receiver must be text")?.into(),
            "max_voice_channels" => c.max_voice_channels = num(k, 0.0, 200.0)? as usize,
            "threshold_db" => c.threshold_db = num(k, 3.0, 40.0)? as f32,
            "hang_s" => c.hang_s = num(k, 1.0, 600.0)?,
            "max_segment_s" => c.max_segment_s = num(k, 5.0, 3600.0)?,
            "min_segment_s" => c.min_segment_s = num(k, 0.0, 60.0)?,
            "min_free_gb" => c.min_free_gb = num(k, 0.0, 100_000.0)?,
            "poll_interval_s" => c.poll_interval_s = num(k, 0.5, 60.0)?,
            "flac" => c.flac = o[k].as_bool().ok_or("flac must be true or false")?,
            "bands" => {
                c.bands = o[k]
                    .as_array()
                    .ok_or("bands must be a list")?
                    .iter()
                    .map(parse_band)
                    .collect::<Result<_, _>>()?;
            }
            "ft8" => {
                c.ft8 = o[k]
                    .as_array()
                    .ok_or("ft8 must be a list")?
                    .iter()
                    .map(|e| {
                        let band = e["band"].as_str().ok_or("ft8 entry needs band")?.into();
                        let dial_hz = e["dial_hz"].as_f64().ok_or("ft8 entry needs dial_hz")?;
                        if !(10_000.0..30_000_000.0).contains(&dial_hz) {
                            return Err(format!("ft8 dial_hz {dial_hz} is outside 10 kHz..30 MHz"));
                        }
                        Ok(Ft8Channel { band, dial_hz })
                    })
                    .collect::<Result<_, String>>()?;
            }
            other => return Err(format!("unknown key {other:?}")),
        }
    }
    if c.bands.len() > FT8_OFFSET as usize || c.ft8.len() > (VOICE_OFFSET - FT8_OFFSET) as usize {
        return Err("too many bands or FT8 channels".into());
    }
    Ok(c)
}

/// One `bands` entry: `{"name": "20m", "low_hz": .., "high_hz": .., "sideband": "usb"}`; at most 1.5 MHz wide.
// [@ANCHOR: vcr_config_parse_band]
fn parse_band(e: &Value) -> Result<Band, String> {
    let name = e["name"].as_str().ok_or("band needs a name")?.to_string();
    let low_hz = e["low_hz"].as_f64().ok_or("band needs low_hz")?;
    let high_hz = e["high_hz"].as_f64().ok_or("band needs high_hz")?;
    let sideband = match e["sideband"].as_str() {
        Some("usb") => Sideband::Usb,
        Some("lsb") => Sideband::Lsb,
        _ => return Err(format!("band {name}: sideband must be usb or lsb")),
    };
    if !(10_000.0 <= low_hz && low_hz < high_hz && high_hz <= 30_000_000.0)
        || high_hz - low_hz > 1_500_000.0
    {
        return Err(format!("band {name}: edges {low_hz}..{high_hz} are not a range of at most 1.5 MHz in 10 kHz..30 MHz"));
    }
    if name.is_empty()
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
    {
        return Err(format!(
            "band name {name:?} must be letters, digits, - or _"
        ));
    }
    Ok(Band {
        name,
        low_hz,
        high_hz,
        sideband,
    })
}

#[cfg(test)]
mod tests {
    // Tests [@ANCHOR: vcr_config_sideband]
    // Tests [@ANCHOR: vcr_config_sideband_name]
    // Tests [@ANCHOR: vcr_config_band]
    // Tests [@ANCHOR: vcr_config_ft8_channel]
    // Tests [@ANCHOR: vcr_config_config]
    // Tests [@ANCHOR: vcr_config_default_bands]
    // Tests [@ANCHOR: vcr_config_default_ft8]
    // Tests [@ANCHOR: vcr_config_default]
    // Tests [@ANCHOR: vcr_config_parse]
    // Tests [@ANCHOR: vcr_config_parse_band]
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_and_overrides_and_refusals() {
        let d = parse(&json!({})).unwrap();
        assert_eq!(d, Config::default());
        assert_eq!(d.bands.len(), 8);
        assert_eq!(d.ft8.len(), 9);
        assert!(
            d.ssrc_base >= 0xF000_1000,
            "above the gateway range and the relay rig block"
        );
        assert_eq!(d.bands[3].sideband.name(), "usb");
        assert_eq!(d.bands[2].sideband.name(), "lsb");
        let c = parse(
            &json!({"out_dir": "/tmp/x", "flac": false, "ssrc_base": 0xF300_0000u32,
            "bands": [{"name": "20m", "low_hz": 14.15e6, "high_hz": 14.35e6, "sideband": "usb"}],
            "ft8": [{"band": "20m", "dial_hz": 14.074e6}]}),
        )
        .unwrap();
        assert_eq!((c.bands.len(), c.ft8.len(), c.flac), (1, 1, false));
        assert_eq!(c.out_dir, PathBuf::from("/tmp/x"));
        for bad in [
            json!({"nope": 1}),
            json!({"out_dir": "rel"}),
            json!({"status_group": "10.0.0.1"}),
            json!({"threshold_db": 1}),
            json!({"bands": [{"name": "x", "low_hz": 2e6, "high_hz": 1e6, "sideband": "usb"}]}),
            json!({"bands": [{"name": "../x", "low_hz": 1e6, "high_hz": 2e6, "sideband": "usb"}]}),
            json!({"bands": [{"name": "x", "low_hz": 1e6, "high_hz": 2e6, "sideband": "am"}]}),
            json!({"ft8": [{"band": "x", "dial_hz": 5e7}]}),
            json!([1]),
        ] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }
}
