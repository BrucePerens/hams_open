// SPDX-License-Identifier: AGPL-3.0-or-later
//! bench_mcp: one MCP server (rmcp, stdio) for the bench test equipment: a Siglent SDS1000X-E
//! oscilloscope over the LAN and an Abestop ATM6301 power supply on a USB-serial port. There is no
//! raw-SCPI tool. The instruments are listed in the JSON file named by `BENCH_MCP_CONFIG`, each with
//! its own permission tier (`read_only`, `read_config`, `full`); the server, not the model, refuses a
//! tool above an instrument's tier and does not list tools no instrument may use. `BENCH_MCP_OUT`
//! is the directory for captures and screenshots.

mod audio;
mod ch347;
#[cfg(test)]
mod checklist;
mod config;
mod dsp;
mod elad;
mod example;
#[cfg(test)]
mod fake_scope;
mod fx2;
mod gla;
mod glasgow;
mod link;
mod manual;
mod nanovna;
mod procedure;
mod psu;
mod radioctl;
mod rotator;
mod rx888;
mod sa;
mod scope;
mod scope_guide;
mod scope_more;
mod sdr;
mod serial_guard;
mod spectrum;
#[cfg(test)]
mod testdir;
mod usb_blaster;
mod usb_hub;
mod vna;
mod vna_time;
mod vna_tools;

use config::{Instrument, Kind, Tier};
use link::Link;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    ListResourcesResult, ListToolsResult, PaginatedRequestParams, ReadResourceRequestParams,
    ReadResourceResponse, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::transport::stdio;
use rmcp::{ErrorData as McpError, ServerHandler, ServiceExt};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

struct ToolSpec {
    name: &'static str,
    tier: Tier,
    /// Instrument kinds the tool applies to.
    kinds: &'static [Kind],
    desc: &'static str,
    props: &'static str,
    required: &'static [&'static str],
}

const ANY: &[Kind] = &[Kind::Scope, Kind::Psu];
const WITH_VNA: &[Kind] = &[Kind::Scope, Kind::Psu, Kind::Vna, Kind::Sdr];

const TOOLS: &[ToolSpec] = &[
    ToolSpec { name: "bench_list", tier: Tier::ReadOnly, kinds: ANY, desc: "List the configured instruments with their driver and permission tier.", props: "{}", required: &[] },
    ToolSpec { name: "bench_identify", tier: Tier::ReadOnly, kinds: WITH_VNA, desc: "Instrument identity (*IDN?).", props: r#"{"instrument":{"type":"string"}}"#, required: &[] },
    ToolSpec { name: "bench_status", tier: Tier::ReadOnly, kinds: WITH_VNA,
        desc: "Scope: running/stopped, timebase, sample rate, per-channel volts/div, offset, coupling, probe attenuation. Supply: output on/off, setpoints, protection limits, measured volts and amps. VNA: USB and codecs found, IF, time per point, RF level.",
        props: r#"{"instrument":{"type":"string"}}"#, required: &[] },
    ToolSpec { name: "bench_measure", tier: Tier::ReadOnly, kinds: ANY,
        desc: "Scope: the scope's own parameter measurements on a channel (values **** mean it could not measure them). Supply: measured voltage, current and power.",
        props: r#"{"instrument":{"type":"string"},"channel":{"type":"integer","enum":[1,2]},"items":{"type":"array","items":{"type":"string","enum":["PKPK","MAX","MIN","AMPL","TOP","BASE","CMEAN","MEAN","RMS","CRMS","OVSN","FPRE","OVSP","RPRE","PER","FREQ","PWID","NWID","RISE","FALL","WID","DUTY","NDUTY"]},"description":"scope only; default PKPK,MEAN,FREQ,DUTY"},"statistics":{"type":"integer","description":"scope only: 2 to 100 repeated readings per item, returned as mean, min, max and standard deviation"}}"#, required: &[] },
    ToolSpec { name: "bench_capture", tier: Tier::ReadOnly, kinds: &[Kind::Scope],
        desc: "Read the scope channel's waveform memory, scale to volts, save it as little-endian f32 and return a summary (min, max, mean, peak-to-peak, rising edges, estimated frequency, sample interval, file). Refuses a stopped scope unless allow_stopped is true, because a stopped scope returns a frozen old frame.",
        props: r#"{"instrument":{"type":"string"},"channel":{"type":"integer","enum":[1,2]},"allow_stopped":{"type":"boolean"}}"#, required: &["channel"] },
    ToolSpec { name: "bench_scope_spectrum", tier: Tier::ReadConfig, kinds: &[Kind::Scope],
        desc: "Scope: the spectrum of a channel, computed on the host from the waveform memory (so it does not depend on the scope's own FFT or its trigger): window (rect, hanning, hamming, blackman), points (power of two, default 131072; resolution = sample rate / points), optional timebase_s (sets the scope's time per division first), and the strongest peaks with frequency and level (dBV rms at the scope input and dBm into 50 ohms). Use it to check a generator's fundamental and harmonics; lines more than about 45 dB below the strongest are not reliable (8-bit samples).",
        props: r#"{"instrument":{"type":"string"},"channel":{"type":"integer","enum":[1,2]},"window":{"type":"string","enum":["rect","hanning","hamming","blackman"]},"points":{"type":"integer"},"memory_depth":{"type":"string","description":"scope memory depth, e.g. 14K, 140K, 1.4M, 14M"},"timebase_s":{"type":"number"},"peaks":{"type":"integer"},"range_db":{"type":"number"},"allow_stopped":{"type":"boolean"}}"#, required: &["channel"] },
    ToolSpec { name: "bench_scope_math", tier: Tier::ReadConfig, kinds: &[Kind::Scope],
        desc: "Scope: channel math on the host, `op` add, sub, mul or div of channel 1 and channel 2, sample by sample (the scope's own math was not used). A running scope is stopped for the two readings so both come from one frame and is put back in its mode. Saves the result as little-endian f32 and returns min, max, mean, rms and the number of divisions by a near-zero value.",
        props: r#"{"instrument":{"type":"string"},"op":{"type":"string","enum":["add","sub","mul","div"]}}"#, required: &["op"] },
    ToolSpec { name: "bench_scope_cursors", tier: Tier::ReadOnly, kinds: &[Kind::Scope],
        desc: "Scope: the value of a channel at up to eight times (`times_s`, seconds from the first sample of the waveform memory, linear interpolation) and, with two times, the time difference, the voltage difference and 1 over the time difference. Host computed from the waveform memory.",
        props: r#"{"instrument":{"type":"string"},"channel":{"type":"integer","enum":[1,2]},"times_s":{"type":"array","items":{"type":"number"}},"allow_stopped":{"type":"boolean"}}"#, required: &["channel","times_s"] },
    ToolSpec { name: "bench_scope_acquire", tier: Tier::ReadConfig, kinds: &[Kind::Scope],
        desc: "Scope acquisition: `mode` sampling, peak_detect, average (with `average_count`, a power of two from 4 to 1024) or high_resolution, and `memory_depth`; always reads back the mode, depth and sample rate. Commands from the programming guide, read-back shows what the scope accepted.",
        props: r#"{"instrument":{"type":"string"},"mode":{"type":"string","enum":["sampling","peak_detect","average","high_resolution"]},"average_count":{"type":"integer"},"memory_depth":{"type":"string","description":"7K, 70K, 700K or 7M"}}"#, required: &[] },
    ToolSpec { name: "bench_scope_channel", tier: Tier::ReadConfig, kinds: &[Kind::Scope],
        desc: "Scope channel settings: `bandwidth_limit` and `invert` of a channel, read back. (Probe attenuation, coupling, volts per division and offset are bench_set.)",
        props: r#"{"instrument":{"type":"string"},"channel":{"type":"integer","enum":[1,2]},"bandwidth_limit":{"type":"boolean"},"invert":{"type":"boolean"}}"#, required: &["channel"] },
    ToolSpec { name: "bench_scope_display", tier: Tier::ReadConfig, kinds: &[Kind::Scope],
        desc: "Scope display: `screen_saver` (OFF or 1MIN to 60MIN; the display sleeps after 30 minutes by default, SCPI and screenshots still work asleep), `grid` (FULL, HALF, OFF), `trace_intensity` with `grid_intensity` (0 to 100), `xy` (XY mode on or off), `persistence` (OFF, INFINITE, 1, 5, 10 or 30 seconds), `dot_join` (dots instead of vectors) and `menu`, read back.",
        props: r#"{"instrument":{"type":"string"},"screen_saver":{"type":"string"},"grid":{"type":"string","enum":["FULL","HALF","OFF"]},"trace_intensity":{"type":"integer"},"grid_intensity":{"type":"integer"},"xy":{"type":"boolean"},"persistence":{"type":["string","integer"]},"dot_join":{"type":"boolean"},"menu":{"type":"boolean"}}"#, required: &[] },
    ToolSpec { name: "bench_scope_history", tier: Tier::ReadConfig, kinds: &[Kind::Scope],
        desc: "Scope history (segmented memory): `history` (mode on or off), `list` (the frame list), `frame` (select a frame), and `frames` (up to 20 frame numbers, with `channel`): each is selected and its time stamp, its summary (min, max, peak-to-peak) and, with `save`, its waveform as little-endian f32 volts are returned. History recording itself is the scope's own function (turn history on after a stop); the settings are read back. From the programming guide, not yet checked on firmware 1.3.27.",
        props: r#"{"instrument":{"type":"string"},"history":{"type":"boolean"},"list":{"type":"boolean"},"frame":{"type":"integer"},"frames":{"type":"array","items":{"type":"integer"}},"channel":{"type":"integer","enum":[1,2]},"save":{"type":"boolean"}}"#, required: &[] },
    ToolSpec { name: "bench_scope_reference", tier: Tier::ReadConfig, kinds: &[Kind::Scope],
        desc: "Scope reference waveforms: `location` (REFA to REFD), `source` (C1, C2, MATH), `save` (store the source's screen waveform in the location and show it), `display`, `position_v`, `scale_v` (500 uV to 10 V) and `close` (close the reference function); the settings are read back. The guide has no command to read a reference trace back or compare it, so use bench_screenshot to see it. From the programming guide, not yet checked on firmware 1.3.27.",
        props: r#"{"instrument":{"type":"string"},"location":{"type":"string","enum":["REFA","REFB","REFC","REFD"]},"source":{"type":"string","enum":["C1","C2","MATH"]},"save":{"type":"boolean"},"display":{"type":"boolean"},"position_v":{"type":"number"},"scale_v":{"type":"number"},"close":{"type":"boolean"}}"#, required: &[] },
    ToolSpec { name: "bench_scope_setup", tier: Tier::ReadConfig, kinds: &[Kind::Scope],
        desc: "Scope setups: `save_slot` (1 to 20, `*SAV`) and `recall_slot` (0 to 20, `*RCL`; 0 is the default setup) in the scope's own memory; `export` (true) saves the whole setup (`PNSU?`) to a file in the output directory and returns its name; `import` (that file name) restores it. The scope's USB file functions are not used. A recall or import changes every setting of the scope. From the programming guide, not yet checked on firmware 1.3.27.",
        props: r#"{"instrument":{"type":"string"},"save_slot":{"type":"integer"},"recall_slot":{"type":"integer"},"export":{"type":"boolean"},"import":{"type":"string"}}"#, required: &[] },
    ToolSpec { name: "bench_scope_passfail", tier: Tier::ReadConfig, kinds: &[Kind::Scope],
        desc: "Scope pass/fail mask test: `enable`, `source` (C1 or C2), `x_mask_div` with `y_mask_div` (tolerance, 0.04 to 4 in steps of 0.04), `create_mask` (build the mask round the source waveform; only while the test is on and stopped), `display`, `stop_on_fail`, `output` (buzzer), `clear` (zero the counts) and `run`; always returns the failed, passed and total counts. Mask files are not offered (a two-channel scope does not support them). From the programming guide, not yet checked on firmware 1.3.27.",
        props: r#"{"instrument":{"type":"string"},"enable":{"type":"boolean"},"source":{"type":"string","enum":["C1","C2"]},"x_mask_div":{"type":"number"},"y_mask_div":{"type":"number"},"create_mask":{"type":"boolean"},"display":{"type":"boolean"},"stop_on_fail":{"type":"boolean"},"output":{"type":"boolean"},"clear":{"type":"boolean"},"run":{"type":"boolean"}}"#, required: &[] },
    ToolSpec { name: "bench_scope_measure_custom", tier: Tier::ReadConfig, kinds: &[Kind::Scope],
        desc: "Scope's own measurement list: `clear` (remove installed measurements), `install` (up to 5 of {item, channel}, the guide's items PKPK, MAX, MIN, AMPL, TOP, BASE, CMEAN, MEAN, STDEV, VSTD, RMS, CRMS, OVSN, FPRE, OVSP, RPRE, LEVELX, DELAY, TIMEL, PER, FREQ, PWID, NWID, RISE, FALL, WID, DUTY, NDUTY), `statistics` (on, off, reset), `delay` ({type PHA, FRR, FRF, FFR, FFF, LRR, LRF, LFR, LFF or SKEW, sources C1-C2 or C2-C1}), the measurement gate (`gate`, `gate_a_s`, `gate_b_s`) and `snapshot` (channel: every item at once). Always returns the installed measurements and, with statistics on, each one's current, mean, min, max, standard deviation and count. From the programming guide (`PACU` is a command, not a query), not yet checked on firmware 1.3.27.",
        props: r#"{"instrument":{"type":"string"},"clear":{"type":"boolean"},"install":{"type":"array","items":{"type":"object","properties":{"item":{"type":"string"},"channel":{"type":"integer","enum":[1,2]}}}},"statistics":{"type":"string","enum":["on","off","reset"]},"delay":{"type":"object","properties":{"type":{"type":"string"},"sources":{"type":"string","enum":["C1-C2","C2-C1"]}}},"gate":{"type":"boolean"},"gate_a_s":{"type":"number"},"gate_b_s":{"type":"number"},"snapshot":{"type":"integer","enum":[1,2]}}"#, required: &[] },
    ToolSpec { name: "bench_scope_counter", tier: Tier::ReadOnly, kinds: &[Kind::Scope],
        desc: "Scope hardware frequency counter (CYMT? and CYMT_HW?): the scope's text and the value in hertz, coarse and full precision. It counts the trigger source's level crossings; below 10 Hz the scope answers 10Hz or <10Hz (no hertz value). The guide lists no DVM or histogram for this series. From the programming guide, not yet checked on firmware 1.3.27.",
        props: r#"{"instrument":{"type":"string"}}"#, required: &[] },
    ToolSpec { name: "bench_scope_math_native", tier: Tier::ReadConfig, kinds: &[Kind::Scope],
        desc: "The scope's own math and FFT (the host-side bench_scope_math and bench_scope_spectrum do not use them): `equation` (C1+C2, C1-C2, C1*C2, C1/C2, or channels swapped, or FFTC1, INTGC1, DIFFC1, SQRTC1, also C2), `scale_v`, `position` (-255 to 255), `invert`, and the FFT's `fft_window` (RECT, BLAC, HANN, HAMM, FLATTOP), `fft_center_hz`, `fft_unit` (VRMS, DBM, DBVRMS), `fft_scale`, `fft_position_v`, `fft_screen` (OFF, ON, EXCLU), read back. `read` returns the math trace (not FFT) decoded to volts and saved as little-endian f32; for an FFT it returns the raw trace's summary and the peak's position with an ASSUMED frequency (the guide says an FFT trace cannot be read). From the programming guide, not yet checked on firmware 1.3.27; how to switch the math trace on is not in the guide.",
        props: r#"{"instrument":{"type":"string"},"equation":{"type":"string"},"scale_v":{"type":"number"},"position":{"type":"integer"},"invert":{"type":"boolean"},"fft_window":{"type":"string","enum":["RECT","BLAC","HANN","HAMM","FLATTOP"]},"fft_center_hz":{"type":"number"},"fft_unit":{"type":"string","enum":["VRMS","DBM","DBVRMS"]},"fft_scale":{"type":"number"},"fft_position_v":{"type":"number"},"fft_screen":{"type":"string","enum":["OFF","ON","EXCLU"]},"read":{"type":"boolean"}}"#, required: &[] },
    ToolSpec { name: "bench_scope_cursor_native", tier: Tier::ReadConfig, kinds: &[Kind::Scope],
        desc: "The scope's own cursors on a channel: `mode` (OFF, MANUAL, TRACK), `type` (X, Y, X-Y), positions `x1_s`, `x2_s`, `y1_v`, `y2_v` (manual) or `track_x1_s`, `track_x2_s` (track), and with the cursors on their values: time difference, its reciprocal frequency, the two times, voltage difference and the two voltages. (bench_scope_cursors reads values at chosen times from the waveform memory instead.) From the programming guide, not yet checked on firmware 1.3.27.",
        props: r#"{"instrument":{"type":"string"},"channel":{"type":"integer","enum":[1,2]},"mode":{"type":"string","enum":["OFF","MANUAL","TRACK"]},"type":{"type":"string","enum":["X","Y","X-Y"]},"x1_s":{"type":"number"},"x2_s":{"type":"number"},"y1_v":{"type":"number"},"y2_v":{"type":"number"},"track_x1_s":{"type":"number"},"track_x2_s":{"type":"number"}}"#, required: &["channel"] },
    ToolSpec { name: "bench_scope_trigger", tier: Tier::ReadConfig, kinds: &[Kind::Scope],
        desc: "Scope serial triggers and the pattern trigger. `serial`: {bus (i2c, spi, uart, can, lin), settings} sets the trigger type to SERIAL and writes the guide's parameters for that bus, named in lower case (i2c: scl, sda, con, addr, data, dat2, qual, rw, alen, dlen; spi: clk, clk_edge, clk_tim, mosi, miso, cstp, cs, ncs, trty, data, dlen, bit; uart: rx, tx, trty, con, qual, data, baud, dlen, par, pol, stop, bit; can: canh, con, id, idl, data, dat2, baud; lin: src, con, id, data, dat2, baud); a source is C1 or C2 with an optional threshold, for example \"C1,0.2V\". `pattern`: {c1, c2 (L, H or X), state (AND, OR, NAND, NOR)}. Every value is checked before anything is sent and read back. From the programming guide; these may be licensed options, the read-back shows what the unit accepted; not yet checked on firmware 1.3.27.",
        props: r#"{"instrument":{"type":"string"},"serial":{"type":"object","properties":{"bus":{"type":"string","enum":["i2c","spi","uart","can","lin"]},"settings":{"type":"object"}}},"pattern":{"type":"object","properties":{"c1":{"type":"string","enum":["L","H","X"]},"c2":{"type":"string","enum":["L","H","X"]},"state":{"type":"string","enum":["AND","OR","NAND","NOR"]}}}}"#, required: &[] },
    ToolSpec { name: "bench_scope_decode", tier: Tier::ReadConfig, kinds: &[Kind::Scope],
        desc: "Scope serial decode: `on` (decode on or off), `bus` (1 or 2), `list` (OFF, D1, D2), `format` (BIN, DEC, HEX) and, with `bus`, `protocol` (i2c, spi, uart, can, lin) with `settings` (the guide's parameters in lower case, e.g. i2c: dis, scl, sclt, sda, sdat, rw; spi: dis, clk, clkt, edge, miso, misot, mosi, mosit, cstp, cs, cst, ncs, ncst, tim, bit, dlen; uart: dis, rx, rxt, tx, txt, baud, dlen, par, stop, pol, bit; can: dis, canh, canht, canl, canlt, src, baud; lin: dis, src, srct, baud; sources C1 or C2, thresholds in volts). The guide has no query for the bus settings and no way to read the decoded frames over SCPI: check them with bench_screenshot. From the programming guide; decode may be a licensed option; not yet checked on firmware 1.3.27.",
        props: r#"{"instrument":{"type":"string"},"on":{"type":"boolean"},"bus":{"type":"integer","enum":[1,2]},"list":{"type":"string","enum":["OFF","D1","D2"]},"format":{"type":"string","enum":["BIN","DEC","HEX"]},"protocol":{"type":"string","enum":["i2c","spi","uart","can","lin"]},"settings":{"type":"object"}}"#, required: &[] },
    ToolSpec { name: "bench_screenshot", tier: Tier::ReadOnly, kinds: &[Kind::Scope], desc: "Save the scope screen as an image file and return its path.", props: r#"{"instrument":{"type":"string"}}"#, required: &[] },
    ToolSpec { name: "bench_set", tier: Tier::ReadConfig, kinds: ANY,
        desc: "Scope: timebase_s (seconds per division), vdiv_v, offset_v, coupling (A1M/D1M/GND), attenuation (probe ratio), trigger_mode (AUTO/NORM/SINGLE/STOP); channel selects which channel. Supply: voltage_v and current_a setpoints, each capped by the max_volts and max_amps in the server's config; does not change the output state.",
        props: r#"{"instrument":{"type":"string"},"channel":{"type":"integer","enum":[1,2]},"timebase_s":{"type":"number"},"vdiv_v":{"type":"number"},"offset_v":{"type":"number"},"coupling":{"type":"string","enum":["A1M","D1M","GND"]},"attenuation":{"type":"number"},"trigger_type":{"type":"string","enum":["EDGE","SLEW","GLIT","INTV","RUNT","TV","DROP"],"description":"trigger type on `channel`; the type's other parameters keep the scope's own values"},"trigger_mode":{"type":"string","enum":["AUTO","NORM","SINGLE","STOP"]},"voltage_v":{"type":"number"},"current_a":{"type":"number"}}"#, required: &[] },
    ToolSpec { name: "bench_psu_output", tier: Tier::Full, kinds: &[Kind::Psu],
        desc: "DRIVES A LOAD: switch the supply output on (or off). On is refused unless the setpoints stored in the supply are within the configured max_volts and max_amps, needs confirm_load_connected: true from the person at the bench, and this server switches the output off again after for_s seconds (default and ceiling: the config's max_on_s, 600 s unless set) because the driver knows of no output timer in the supply. dry_run: true reads the stored setpoints and returns the plan without switching anything. To put the supply in its safe state use bench_psu_safe_state.",
        props: r#"{"instrument":{"type":"string"},"on":{"type":"boolean"},"for_s":{"type":"number","description":"seconds until this server switches the output off again, 1 to the config's max_on_s"},"confirm_load_connected":{"type":"boolean","description":"true: the person at the bench says the load is connected and this output may be driven"},"dry_run":{"type":"boolean","description":"true: return the plan, switch nothing"}}"#, required: &["on"] },
    ToolSpec { name: "bench_psu_safe_state", tier: Tier::ReadConfig, kinds: &[Kind::Psu],
        desc: "Supply: switch the output off and read it back to prove it (up to three tries). Safe at any time; use it first when anything went wrong. If the supply will not confirm off, the error says what to do by hand.",
        props: r#"{"instrument":{"type":"string"}}"#, required: &[] },
    ToolSpec { name: "bench_vna_sweep", tier: Tier::ReadConfig, kinds: &[Kind::Vna],
        desc: "VNA: a linear sweep of start_hz to stop_hz in `points` points (1 to 401, about 0.2 s each at 60 ms per point; the unit emits for six point times) with RF on the TX port, measuring S21 (RX channel) and S11 (reflection channel). The results are raw ratios, not calibrated: the cable, bridge and front-end are not removed. Saves a CSV (frequency, S21 and S11 as re/im, dB and degrees) and returns a summary, and the rows themselves when there are at most 51 points. if_hz (a divisor of 48 kHz such as 12000, 6000 or 4000), point_ms (0.2 to 100) and rf_level (0 to 16383) override the instrument's settings for this sweep.",
        props: r#"{"instrument":{"type":"string"},"start_hz":{"type":"number"},"stop_hz":{"type":"number"},"points":{"type":"integer"},"if_hz":{"type":"number"},"point_ms":{"type":"number"},"rf_level":{"type":"integer"},"calibration":{"type":"string","description":"a .cal file from bench_vna_calibrate_build"},"cable":{"type":"string","description":"required with calibration: the cable text given when the standards were measured"}}"#, required: &["start_hz"] },
    ToolSpec { name: "bench_vna_power_cycle", tier: Tier::ReadConfig, kinds: &[Kind::Vna],
        desc: "VNA: cold-reset the unit by switching its power-switching hub port off, waiting, and on again (about 12 s in all), then wait for the unit and both codecs and, unless verify is false, check it with a one-point sweep at 10 MHz (RF at the unit's own level, about -17 dBm, on the TX port). The unit keeps no settings across it, so use it to clear the silent state (reference channels read about zero) or a unit that does not answer. Needs hub and hub_port in the instrument's config. bench_vna_sweep already does this by itself once when a point fails after its retries.",
        props: r#"{"instrument":{"type":"string"},"verify":{"type":"boolean","description":"default true"}}"#, required: &[] },
    ToolSpec { name: "bench_vna_generator_on", tier: Tier::ReadConfig, kinds: &[Kind::Vna],
        desc: "VNA signal generator: CW on the TX port at freq_hz (below 360e6, the DDS clock: a higher word does not fit and is refused; above 180e6 the output is the DDS image, not measured on the unit) and level_db (0 to -50, a negative attenuation; 0 dB is about -17 dBm; steps verified on a scope from 0 to -40 dB within 0.3 dB). Stays on until bench_vna_generator_off. Do not run a sweep or the meter while it is on.",
        props: r#"{"instrument":{"type":"string"},"freq_hz":{"type":"number"},"level_db":{"type":"number"}}"#, required: &["freq_hz","level_db"] },
    ToolSpec { name: "bench_vna_generator_off", tier: Tier::ReadConfig, kinds: &[Kind::Vna], desc: "VNA signal generator: switch the TX output off. If the unit is modulating (AM or FM) it refuses the request; the tool then USB resets the unit's control chip, which ends the modulation (about 3 s, no power cycle), and only if that fails power cycles the unit through its hub (15 to 90 s, loses all settings; needs the hub in the config).", props: r#"{"instrument":{"type":"string"}}"#, required: &[] },
    ToolSpec { name: "bench_vna_generator_level", tier: Tier::ReadConfig, kinds: &[Kind::Vna], desc: "VNA signal generator: change the level (0 to -50 dB) of a running generator.", props: r#"{"instrument":{"type":"string"},"level_db":{"type":"number"}}"#, required: &["level_db"] },
    ToolSpec { name: "bench_vna_generator_am", tier: Tier::ReadConfig, kinds: &[Kind::Vna],
        desc: "VNA signal generator with amplitude modulation: carrier freq_hz at level_db (default -20), modulated by a sine of mod_hz (1 to 3000, default 500) at depth_pct (1 to 100, default 100). Verified on a scope. The unit then modulates in real time and refuses the switch-off request: bench_vna_generator_off ends it with a USB reset of the unit's control chip (no power cycle).",
        props: r#"{"instrument":{"type":"string"},"freq_hz":{"type":"number"},"level_db":{"type":"number"},"mod_hz":{"type":"number"},"depth_pct":{"type":"number"}}"#, required: &["freq_hz"] },
    ToolSpec { name: "bench_vna_generator_fm", tier: Tier::ReadConfig, kinds: &[Kind::Vna],
        desc: "VNA signal generator with frequency modulation: carrier freq_hz at level_db (default -20), modulated by a sine of mod_hz (1 to 3000, default 500) with a peak deviation of deviation_hz (100 to 300000). Verified on a scope. Like AM, it ends only with a USB reset of the control chip, which bench_vna_generator_off does.",
        props: r#"{"instrument":{"type":"string"},"freq_hz":{"type":"number"},"level_db":{"type":"number"},"mod_hz":{"type":"number"},"deviation_hz":{"type":"number"}}"#, required: &["freq_hz","deviation_hz"] },
    ToolSpec { name: "bench_vna_spectrum", tier: Tier::ReadConfig, kinds: &[Kind::Vna],
        desc: "VNA as a rudimentary spectrum analyzer (RX port): the power in the audio band within band_hz (default 5000, at most 20000) of the unit's LO at each of `points` frequencies from start_hz to stop_hz, in UNCALIBRATED codec counts, with the noise floor and the peaks; point spacing must not exceed band_hz. Use below 100 MHz (unfiltered LO: ghost lines; direct conversion: subharmonic responses; both not characterised). tracking_db (0 to -50) turns the tracking generator on (TX 12 kHz below the LO: a loopback then shows a line at 12 kHz). Do not run it with a generator on.",
        props: r#"{"instrument":{"type":"string"},"start_hz":{"type":"number"},"stop_hz":{"type":"number"},"points":{"type":"integer"},"band_hz":{"type":"number"},"point_ms":{"type":"number"},"tracking_db":{"type":"number"}}"#, required: &["start_hz","stop_hz","points"] },
    ToolSpec { name: "bench_vna_meter", tier: Tier::ReadConfig, kinds: &[Kind::Vna],
        desc: "VNA frequency meter: the frequency of the signal on the RX input within +/-25 Hz of center_hz (param freq_hz), by the phase of RX against the unit's own reference over about 1.7 s (point_ms 60 default; the TX DDS runs at the centre, nothing else may use the unit). Returns the offset in Hz with its standard error and the reading. A TX-to-RX loopback reads 0. The sign and absolute accuracy are not yet verified against an external standard.",
        props: r#"{"instrument":{"type":"string"},"freq_hz":{"type":"number","description":"centre frequency in Hz"},"point_ms":{"type":"number"}}"#, required: &["freq_hz"] },
    ToolSpec { name: "bench_vna_time_domain", tier: Tier::ReadConfig, kinds: &[Kind::Vna],
        desc: "VNA, host only (sends nothing to the unit): the impulse or step response of S11 or S21 of a sweep that bench_vna_sweep wrote (`file`, a .csv name in the output directory), with the vendor's windows (rectangular, hamming, hanning, blackman, blackman_squared), low-pass or band-pass, and optionally a time gate (`gate_start_s`, `gate_stop_s`, `gate_shape`) whose gated frequency response is written to a second CSV. Returns the peak delay and, with `velocity_factor`, the distance (round trip for S11). Low-pass needs a sweep that starts at a multiple of its step (for example 2 MHz to 200 MHz in 100 points).",
        props: r#"{"instrument":{"type":"string"},"file":{"type":"string"},"trace":{"type":"string","enum":["s11","s21"]},"window":{"type":"string","enum":["rectangular","hamming","hanning","blackman","blackman_squared"]},"mode":{"type":"string","enum":["lowpass","bandpass"]},"response":{"type":"string","enum":["impulse","step"]},"time_points":{"type":"integer","description":"8 to 8192, default 512"},"t_max_s":{"type":"number","description":"last time, default half the unaliased range"},"velocity_factor":{"type":"number","description":"0.1 to 1: also return a distance"},"gate_start_s":{"type":"number"},"gate_stop_s":{"type":"number"},"gate_shape":{"type":"string","enum":["rectangular","hamming","hanning","blackman","blackman_squared"]}}"#, required: &["file"] },
    ToolSpec { name: "bench_vna_calibrate_measure", tier: Tier::ReadConfig, kinds: &[Kind::Vna],
        desc: "VNA calibration, step 1: sweep one standard (open, short, load or thru) and store it under `session`, with the settings and the `cable` text (what is between the ports and the reference plane). Repeat for each standard with the same start_hz, stop_hz, points and cable.",
        props: r#"{"instrument":{"type":"string"},"session":{"type":"string"},"standard":{"type":"string","enum":["open","short","load","thru"]},"cable":{"type":"string"},"start_hz":{"type":"number"},"stop_hz":{"type":"number"},"points":{"type":"integer"},"if_hz":{"type":"number"},"point_ms":{"type":"number"},"rf_level":{"type":"integer"}}"#, required: &["session","standard","cable","start_hz","stop_hz","points"] },
    ToolSpec { name: "bench_vna_calibrate_build", tier: Tier::ReadConfig, kinds: &[Kind::Vna],
        desc: "VNA calibration, step 2: build the calibration file of `session` from its stored standards (open+short+load give S11, thru gives S21), optionally with the real kit's published numbers from kit_file (see vnwa_open cal::KitDefinition text format). Apply it with bench_vna_sweep calibration=<file> cable=<same text>; it is refused at other IF, time per point, RF level or cable.",
        props: r#"{"instrument":{"type":"string"},"session":{"type":"string"},"kit_file":{"type":"string"},"created":{"type":"string"}}"#, required: &["session"] },
    ToolSpec { name: "bench_sdr_capture", tier: Tier::ReadConfig, kinds: &[Kind::Sdr],
        desc: "SDR (bladeRF, LimeSDR, RTL-SDR): tune to freq_hz, capture `samples` complex baseband samples (default 262144, up to 16777216) at sample_rate_hz (default 2 MHz) and gain_db (default 30), receive only. Saves the raw I/Q as little-endian f32 pairs and returns RMS level, peak, DC offset, clipped sample count, the noise floor and the strongest peaks (dBFS at the set gain, not calibrated power). A bladeRF below 237.5 MHz needs its XB-200 configured (\"xb200\" in the config). channel 1 is the LimeSDR's second receiver. antenna picks the LimeSDR receive input (LNAH, LNAL or LNAW, the H, L and W connectors of each channel); the default is LNAL, which is what the driver selects at every frequency. The bladeRF has one input. The RTL-SDR (receive only, 24 to 1766 MHz, 0.225 to 0.3 or 0.9 to 3.2 MS/s, gain 0 to 49.6 dB) takes `ppm` (crystal correction, -200 to 200) and has one input; with \"direct_samp\" in its config it tunes 0.1 to 28.8 MHz instead.",
        props: r#"{"ppm":{"type":"number"},"instrument":{"type":"string"},"freq_hz":{"type":"number"},"sample_rate_hz":{"type":"number"},"gain_db":{"type":"number"},"antenna":{"type":"string","enum":["LNAH","LNAL","LNAW"]},"samples":{"type":"integer"},"channel":{"type":"integer","enum":[0,1]}}"#, required: &["freq_hz"] },
    ToolSpec { name: "bench_sdr_survey", tier: Tier::ReadConfig, kinds: &[Kind::Sdr],
        desc: "SDR: a power survey from start_hz to stop_hz, stepping the tuning and stitching the spectra (70 % of each capture's bandwidth is kept; at most 400 steps). Saves a CSV of frequency and dBFS and returns the median floor and the ten strongest peaks. The radio's own DC spike is removed from every step. Use it to look for signals or noise sources; levels are relative to full scale at the set gain.",
        props: r#"{"ppm":{"type":"number"},"instrument":{"type":"string"},"start_hz":{"type":"number"},"stop_hz":{"type":"number"},"sample_rate_hz":{"type":"number"},"gain_db":{"type":"number"},"antenna":{"type":"string","enum":["LNAH","LNAL","LNAW"]},"fft_len":{"type":"integer"},"samples_per_step":{"type":"integer"}}"#, required: &["start_hz"] },
    ToolSpec { name: "bench_sdr_coherence", tier: Tier::ReadConfig, kinds: &[Kind::Sdr],
        desc: "SDR with two receivers (LimeSDR): capture both channels together at freq_hz, repeat `repeats` times with a fresh tune each time, and report the phase and gain of channel 0 relative to channel 1 at the strongest tone, how stable the phase is within a capture and across retunes, and the coherence. Needs one signal on both inputs (a splitter).",
        props: r#"{"instrument":{"type":"string"},"freq_hz":{"type":"number"},"sample_rate_hz":{"type":"number"},"gain_db":{"type":"number"},"antenna":{"type":"string","enum":["LNAH","LNAL","LNAW"]},"repeats":{"type":"integer"}}"#, required: &["freq_hz"] },
    ToolSpec { name: "bench_scope_self_cal", tier: Tier::Full, kinds: &[Kind::Scope],
        desc: "Run the scope's self-calibration (*CAL?). It rewrites the stored calibration, takes a minute or two and drives its own levels onto the inputs. All probes and cables must be disconnected first; confirm_inputs_disconnected must be true, and that must come from the person at the bench. dry_run: true returns the plan and sends nothing.",
        props: r#"{"instrument":{"type":"string"},"confirm_inputs_disconnected":{"type":"boolean"},"dry_run":{"type":"boolean","description":"true: return the plan, send nothing"}}"#, required: &[] },
];

/// A module that owns the `bench_<prefix>_*` tools of one kind of instrument. A new driver of this kind is one row here (and
/// `mod <name>;` above): `call` is reached for every tool whose name starts with `prefix`, `tool_defs` lists its tools, and
/// `sample` is an instrument entry that has it configured at the top tier, so that the manual tests see every module's tools.
/// Alphabetical by prefix, so two rows added at once do not touch the same line.
struct Module {
    prefix: &'static str,
    call: fn(&[Instrument], &str, &Value) -> Result<Value, String>,
    tool_defs: fn(&[Instrument]) -> Vec<Tool>,
    sample: &'static str,
}

const MODULES: &[Module] = &[
    Module {
        prefix: "bench_audio_",
        call: audio::call,
        tool_defs: audio::tool_defs,
        sample: r#""sound":{"driver":"audio","tier":"full"}"#,
    },
    Module {
        prefix: "bench_ch347_",
        call: ch347::call,
        tool_defs: ch347::tool_defs,
        sample: r#""ch347":{"driver":"ch347","tier":"read_config"}"#,
    },
    Module {
        prefix: "bench_elad_",
        call: elad::call,
        tool_defs: elad::tool_defs,
        sample: r#""elad":{"driver":"elad","tier":"read_config","capture_dir":"/var/tmp/bench_elad","fpga_loaded":false}"#,
    },
    Module {
        prefix: "bench_example_",
        call: example::call,
        tool_defs: example::tool_defs,
        sample: r#""example":{"driver":"example","tier":"full","host":"192.0.2.1"}"#,
    },
    Module {
        prefix: "bench_fx2_",
        call: fx2::call,
        tool_defs: fx2::tool_defs,
        sample: r#""fx2":{"driver":"fx2","tier":"full"}"#,
    },
    Module {
        prefix: "bench_gla_",
        call: gla::call,
        tool_defs: gla::tool_defs,
        sample: r#""glasgow":{"driver":"glasgow","tier":"full"}"#,
    },
    Module {
        prefix: "bench_glasgow_",
        call: glasgow::call,
        tool_defs: glasgow::tool_defs,
        sample: r#""glasgow":{"driver":"glasgow","tier":"full"}"#,
    },
    Module {
        prefix: "bench_jtag_",
        call: usb_blaster::call,
        tool_defs: usb_blaster::tool_defs,
        sample: r#""jtag":{"driver":"usb_blaster","tier":"full","allow_flash":true}"#,
    },
    Module {
        prefix: "bench_proc_",
        call: procedure::call,
        tool_defs: procedure::tool_defs,
        sample: r#""procs":{"driver":"procedure","tier":"full"}"#,
    },
    Module {
        prefix: "bench_radioctl_",
        call: radioctl::call,
        tool_defs: radioctl::tool_defs,
        sample: r#""rig":{"driver":"radioctl","tier":"full","rig":"elecraft-kx3","full_power_w":15,"transmit":{"dummy_load":true,"attested_by":"EXAMPLE","attested_on":"TODAY","cabling":"example dummy load","max_power_w":5,"max_seconds":10,"frequency_ranges":[[7000000,7100000]],"allowed_modes":["CW"]}}"#,
    },
    Module {
        prefix: "bench_rotator_",
        call: rotator::call,
        tool_defs: rotator::tool_defs,
        sample: r#""rotor":{"driver":"rotator","tier":"full","radioctld_port":4533}"#,
    },
    Module {
        prefix: "bench_rx888_",
        call: rx888::call,
        tool_defs: rx888::tool_defs,
        sample: r#""rx888":{"driver":"rx888","tier":"read_config"}"#,
    },
    Module {
        prefix: "bench_sa_",
        call: sa::call,
        tool_defs: sa::tool_defs,
        sample: r#""sa":{"driver":"siglent_ssa","tier":"full","host":"192.0.2.42"}"#,
    },
    Module {
        prefix: "bench_usb_",
        call: usb_hub::call,
        tool_defs: usb_hub::tool_defs,
        sample: r#""usb":{"driver":"usb_hub","tier":"full"}"#,
    },
];

pub(crate) fn out_dir() -> PathBuf {
    // [@ANCHOR: bench_mcp_main_out_dir]
    out_dir_for(std::env::var_os("BENCH_MCP_OUT"))
}

/// The output directory for a given `BENCH_MCP_OUT` value (`None`: not set): that path, or `bench_mcp` under the system temp
/// directory, created if missing. `out_dir` passes the environment's value; tests pass their own, so none has to set the
/// process-wide variable that every other test reads.
fn out_dir_for(configured: Option<std::ffi::OsString>) -> PathBuf {
    // [@ANCHOR: bench_mcp_main_out_dir_for]
    match configured {
        Some(path) => {
            let d = PathBuf::from(path);
            let _ = std::fs::create_dir_all(&d);
            d
        }
        None => default_out_dir(),
    }
}

/// Creates `dir` (mode 0700) if missing and checks that it is ours and not writable by group or others.
fn ensure_private_dir(dir: &Path) -> Result<(), String> {
    // [@ANCHOR: bench_mcp_main_ensure_private_dir]
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| format!("cannot create it: {e}"))?;
    let meta = std::fs::metadata(dir).map_err(|e| format!("cannot read it: {e}"))?;
    // SAFETY: geteuid has no arguments and cannot fail.
    if meta.uid() != unsafe { libc::geteuid() } {
        return Err("it belongs to another user".into());
    }
    if meta.mode() & 0o022 != 0 {
        return Err("it is writable by group or others".into());
    }
    Ok(())
}

/// The output directory when nothing configures one: `bench_mcp` under the user's state directory (`XDG_STATE_HOME`, else
/// `~/.local/state`); with neither, a per-user `bench_mcp-<uid>` under the system temp directory.
fn product_default_out_dir() -> PathBuf {
    // [@ANCHOR: bench_mcp_main_product_default_out_dir]
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")));
    match state {
        Some(s) => s.join("bench_mcp"),
        // SAFETY: geteuid has no arguments and cannot fail.
        None => std::env::temp_dir().join(format!("bench_mcp-{}", unsafe { libc::geteuid() })),
    }
}

/// What `out_dir_for(None)` returns: the product default, except in the tests, which share one directory that is removed when the test
/// process exits (so no test run leaves files in the temp directory).
fn default_out_dir() -> PathBuf {
    // [@ANCHOR: bench_mcp_main_default_out_dir]
    #[cfg(test)]
    {
        testdir::process_dir().to_path_buf()
    }
    #[cfg(not(test))]
    {
        let d = product_default_out_dir();
        if let Err(e) = ensure_private_dir(&d) {
            panic!(
                "bench_mcp: refusing the default output directory {}: {e} (set BENCH_MCP_OUT to use another)",
                d.display()
            );
        }
        d
    }
}

/// The instrument a call is for: the named one, or the only one the tool applies to.
fn pick<'a>(
    insts: &'a [Instrument],
    tool: &ToolSpec,
    args: &Value,
) -> Result<&'a Instrument, String> {
    // [@ANCHOR: bench_mcp_pick]
    let fits = |i: &&Instrument| tool.kinds.contains(&i.kind);
    if let Some(n) = args.get("instrument").and_then(|n| n.as_str()) {
        let i = insts.iter().find(|i| i.name == n).ok_or_else(|| {
            format!(
                "no instrument named {n:?} (argument `device`); configured: {}",
                insts
                    .iter()
                    .map(|i| i.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })?;
        return if fits(&i) {
            Ok(i)
        } else {
            Err(format!("{} does not apply to {n:?}", tool.name))
        };
    }
    let all: Vec<&Instrument> = insts.iter().filter(fits).collect();
    match all.as_slice() {
        [one] => Ok(one),
        [] => Err(format!("{} applies to no configured instrument", tool.name)),
        many => Err(format!(
            "name the instrument (argument `device`): {}",
            many.iter()
                .map(|i| i.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

fn connect(i: &Instrument) -> Result<Link, String> {
    // [@ANCHOR: bench_mcp_main_connect]
    match i.kind {
        Kind::Scope => {
            // A scope still holding a dead session resets the first queries: wait it out (37 s by default, `connect_waits_s`) before reporting NO-GO.
            let host = i.host.as_deref().unwrap_or_default();
            let waits: Vec<_> = i
                .connect_waits_s
                .iter()
                .map(|w| std::time::Duration::from_secs_f64(*w))
                .collect();
            Link::tcp_checked(host, i.port, &waits, &|h, p| Link::scope_state(h, &[p, 80]))
        }
        Kind::Psu => Link::serial(i.serial.as_deref().unwrap_or_default(), i.baud),
        // Every other kind has its own tool module (`MODULES`) or driver and opens its own link.
        _ => Err(format!("{:?} instruments have no SCPI link", i.kind)),
    }
}

/// One call at a time per instrument: a serial port or a scope socket has a single conversation.
fn instrument_lock(name: &str) -> Arc<Mutex<()>> {
    // [@ANCHOR: bench_mcp_main_instrument_lock]
    static LOCKS: Mutex<Option<HashMap<String, Arc<Mutex<()>>>>> = Mutex::new(None);
    let mut g = LOCKS.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(HashMap::new)
        .entry(name.to_string())
        .or_default()
        .clone()
}

/// `device` is the name of an instance, the same as `instrument`; giving both with different names is an error.
fn with_device(args: &Value) -> Result<Value, String> {
    // [@ANCHOR: bench_mcp_main_device_arg]
    let Some(d) = args.get("device").filter(|d| !d.is_null()) else {
        return Ok(args.clone());
    };
    let d = d
        .as_str()
        .ok_or("device must be the name of an instrument")?;
    if let Some(i) = args.get("instrument").and_then(|i| i.as_str()) {
        if i != d {
            return Err(format!(
                "device {d:?} and instrument {i:?} differ; give one"
            ));
        }
    }
    let mut a = args.clone();
    a["instrument"] = json!(d);
    Ok(a)
}

/// `bench_identify` and `bench_status` without a device, when several instruments could answer: every one of them, each with its
/// kind, driver, tier and state (`ok` with its answer, or `error` with the reason), so one absent instrument does not hide the rest.
fn survey(insts: &[Instrument], tool: &ToolSpec, name: &str, args: &Value) -> Value {
    // [@ANCHOR: bench_mcp_main_survey]
    let rows: Vec<Value> = insts
        .iter()
        .filter(|i| tool.kinds.contains(&i.kind))
        .map(|i| {
            let mut a = args.clone();
            a["instrument"] = json!(i.name);
            let r = call(insts, name, &a);
            json!({"name": i.name, "kind": format!("{:?}", i.kind), "driver": i.driver, "tier": format!("{:?}", i.tier),
                   "state": if r.is_ok() { "ok" } else { "error" },
                   "result": r.as_ref().ok(), "error": r.as_ref().err()})
        })
        .collect();
    json!({"instruments": rows})
}

fn call(insts: &[Instrument], name: &str, args: &Value) -> Result<Value, String> {
    // [@ANCHOR: bench_mcp_main_call]
    let args = &with_device(args)?;
    if manual::is_manual_tool(name) {
        return manual::call(name, args);
    }
    if let Some(module) = MODULES.iter().find(|m| name.starts_with(m.prefix)) {
        return (module.call)(insts, name, args);
    }
    let tool = TOOLS
        .iter()
        .find(|t| t.name == name)
        .ok_or_else(|| format!("unknown tool {name}"))?;
    if name == "bench_list" {
        return Ok(json!(insts
            .iter()
            .map(|i| json!({"name": i.name, "driver": i.driver, "tier": format!("{:?}", i.tier)}))
            .collect::<Vec<_>>()));
    }
    if matches!(name, "bench_identify" | "bench_status")
        && args.get("instrument").is_none()
        && insts
            .iter()
            .filter(|i| tool.kinds.contains(&i.kind))
            .count()
            > 1
    {
        return Ok(survey(insts, tool, name, args));
    }
    let inst = pick(insts, tool, args)?;
    if inst.tier < tool.tier {
        return Err(format!(
            "{name} needs tier {:?}; {:?} is configured at {:?}",
            tool.tier, inst.name, inst.tier
        ));
    }
    let lock = instrument_lock(&inst.name);
    let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
    // Instances on one power-switching hub take turns switching it (after their own lock, always in this order).
    let hub_lock = inst.vna.hub.as_ref().filter(|_| {
        inst.kind == Kind::Vna
            && matches!(name, "bench_vna_power_cycle" | "bench_vna_generator_off")
    });
    let hub_lock = hub_lock.map(|h| instrument_lock(&format!("hub:{}", h.hub)));
    let _hub_held = hub_lock
        .as_ref()
        .map(|l| l.lock().unwrap_or_else(|e| e.into_inner()));
    if name == "bench_vna_time_domain" {
        // Reads a stored sweep: no unit is needed, whichever VNA driver made it.
        return vna_time::time_domain(args, &out_dir());
    }
    if inst.kind == Kind::Vna && inst.driver == "nanovna" {
        return nanovna::call(inst, name, args, &out_dir());
    }
    if inst.kind == Kind::Vna {
        // The unit's recovery inside measurements power cycles through the hub module's implementation.
        vna::install_power_hook();
        // Arguments are refused before the unit is looked for.
        if name == "bench_vna_sweep" {
            vna::sweep_args(args, &inst.vna)?;
        }
        vna::ensure_present(name, &vnwa_open::power::unit_present)?;
        return match name {
            "bench_identify" => Ok(vna::identify(&inst.vna)),
            "bench_status" => vna::status(&inst.vna, &vna::Hardware),
            "bench_vna_sweep" => vna::sweep(&inst.vna, args, &out_dir(), &vna::Hardware),
            "bench_vna_power_cycle" => vna::power_cycle(&inst.vna, args),
            "bench_vna_generator_on" => vna_tools::generator_on(args),
            "bench_vna_generator_off" => vna_tools::generator_off(&inst.vna),
            "bench_vna_generator_fm" => vna_tools::generator_fm(args),
            "bench_vna_generator_level" => vna_tools::generator_level(args),
            "bench_vna_generator_am" => vna_tools::generator_am(args),
            "bench_vna_meter" => vna_tools::meter(&inst.vna, args),
            "bench_vna_spectrum" => {
                vna_tools::spectrum(&inst.vna, args, &out_dir(), &vna::Hardware)
            }
            "bench_vna_calibrate_measure" => {
                vna_tools::calibrate_measure(&inst.vna, args, &out_dir(), &vna::Hardware)
            }
            "bench_vna_calibrate_build" => vna_tools::calibrate_build(args, &out_dir()),
            _ => Err(format!("{name} does not apply to {:?}", inst.name)),
        };
    }
    if inst.kind == Kind::Sdr {
        return match name {
            "bench_identify" | "bench_status" => sdr::identify(&inst.sdr),
            "bench_sdr_capture" => sdr::capture(&inst.sdr, args, &out_dir()),
            "bench_sdr_survey" => sdr::survey(&inst.sdr, args, &out_dir()),
            "bench_sdr_coherence" => sdr::coherence(&inst.sdr, args),
            _ => Err(format!("{name} does not apply to {:?}", inst.name)),
        };
    }
    let mut l = connect(inst)?;
    let lim = psu::Limits {
        max_volts: inst.max_volts,
        max_amps: inst.max_amps,
        max_on_s: inst.max_on_s,
    };
    match (name, inst.kind) {
        ("bench_identify", _) => Ok(json!({"idn": l.query("*IDN?")?})),
        ("bench_status", Kind::Scope) => scope::status(&mut l),
        ("bench_status", Kind::Psu) => psu::state(&mut l),
        ("bench_measure", Kind::Scope) => scope::measure(&mut l, args),
        ("bench_measure", Kind::Psu) => psu::measure(&mut l),
        ("bench_capture", _) => scope::capture(&mut l, args, &out_dir()),
        ("bench_scope_spectrum", Kind::Scope) => scope::spectrum(&mut l, args, &out_dir()),
        ("bench_scope_math", Kind::Scope) => scope_more::math(&mut l, args, &out_dir()),
        ("bench_scope_cursors", Kind::Scope) => scope_more::cursors(&mut l, args),
        ("bench_scope_acquire", Kind::Scope) => scope_more::acquire(&mut l, args),
        ("bench_scope_channel", Kind::Scope) => scope_more::channel(&mut l, args),
        ("bench_scope_display", Kind::Scope) => scope_more::display(&mut l, args),
        ("bench_scope_history", Kind::Scope) => scope_guide::history(&mut l, args, &out_dir()),
        ("bench_scope_reference", Kind::Scope) => scope_guide::reference(&mut l, args),
        ("bench_scope_setup", Kind::Scope) => scope_guide::setup(&mut l, args, &out_dir()),
        ("bench_scope_passfail", Kind::Scope) => scope_guide::passfail(&mut l, args),
        ("bench_scope_measure_custom", Kind::Scope) => scope_guide::measure_custom(&mut l, args),
        ("bench_scope_counter", Kind::Scope) => scope_guide::counter(&mut l),
        ("bench_scope_math_native", Kind::Scope) => {
            scope_guide::math_native(&mut l, args, &out_dir())
        }
        ("bench_scope_cursor_native", Kind::Scope) => scope_guide::cursor_native(&mut l, args),
        ("bench_scope_trigger", Kind::Scope) => scope_guide::trigger(&mut l, args),
        ("bench_scope_decode", Kind::Scope) => scope_guide::decode(&mut l, args),
        ("bench_screenshot", _) => scope::screenshot(&mut l, &out_dir()),
        ("bench_set", Kind::Scope) => scope::set(&mut l, args),
        ("bench_set", Kind::Psu) => psu::set(&mut l, args, &lim),
        ("bench_psu_safe_state", _) => {
            psu::safe_state(&mut l, &psu_timer(&inst.name, lock.clone()))
        }
        ("bench_psu_output", _) => psu_output(
            inst,
            &mut l,
            args,
            &lim,
            &psu_timer(&inst.name, lock.clone()),
        ),
        ("bench_scope_self_cal", _) => scope::self_cal(&mut l, args),
        _ => Err(format!("{name} does not apply to {:?}", inst.name)),
    }
}

/// The switch-off timer state of a supply, one per instrument name, sharing the instrument's lock.
fn psu_timer(name: &str, lock: Arc<Mutex<()>>) -> psu::Timer {
    // [@ANCHOR: bench_mcp_main_psu_timer]
    static TIMERS: Mutex<Option<HashMap<String, Arc<std::sync::atomic::AtomicU64>>>> =
        Mutex::new(None);
    let mut g = TIMERS.lock().unwrap_or_else(|e| e.into_inner());
    let generation = g
        .get_or_insert_with(HashMap::new)
        .entry(name.to_string())
        .or_default()
        .clone();
    psu::Timer { lock, generation }
}

/// Switches off every supply that had an output command in this process (its switch-off timer dies with the process, so a
/// supply left on by `bench_psu_output` would otherwise stay on after the server stops). `open` gives the link to a supply.
fn switch_off_supplies(
    insts: &[Instrument],
    open: impl Fn(&Instrument) -> Result<Link, String>,
) -> Vec<(String, Result<(), String>)> {
    // [@ANCHOR: bench_mcp_main_psu_exit_off]
    let mut out = Vec::new();
    for i in insts.iter().filter(|i| i.kind == Kind::Psu) {
        let timer = psu_timer(&i.name, instrument_lock(&i.name));
        if timer.generation.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            continue;
        }
        let r = open(i).and_then(|mut l| psu::safe_state(&mut l, &timer).map(|_| ()));
        out.push((i.name.clone(), r));
    }
    out
}

/// What the server stops when it ends: its runs, the keyed rig, the Glasgow daemon, and any supply it switched on.
// [@ANCHOR: bench_mcp_main_shutdown_all]
fn shutdown_all(insts: &[Instrument]) {
    shutdown_only(insts, "", None);
}

/// `shutdown_all` limited to the rigs and instruments named with `prefix` and the runs using the directory `dir` (all of them
/// for `""` and `None`), so a test can run it without stopping what other tests have started.
// [@ANCHOR: bench_mcp_main_shutdown_only]
fn shutdown_only(insts: &[Instrument], prefix: &str, dir: Option<&std::path::Path>) {
    procedure::stop_all(dir);
    radioctl::shutdown_prefix(prefix);
    glasgow::shutdown_prefix(prefix);
    for (name, r) in switch_off_supplies(insts, connect) {
        if let Err(e) = r {
            eprintln!("bench_mcp: could not switch off the supply {name:?} at exit: {e}");
        }
    }
}

/// `bench_psu_output`: the arguments are checked before the supply is asked anything.
fn psu_output(
    inst: &Instrument,
    l: &mut Link,
    args: &Value,
    lim: &psu::Limits,
    timer: &psu::Timer,
) -> Result<Value, String> {
    // [@ANCHOR: bench_mcp_main_psu_output]
    let flag = |k: &str| match args.get(k) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("{k} must be true or false")),
    };
    let on = args
        .get("on")
        .and_then(|v| v.as_bool())
        .ok_or("on must be true or false")?;
    let (dry, confirmed) = (flag("dry_run")?, flag("confirm_load_connected")?);
    if !on {
        return if dry {
            Ok(json!({"dry_run": true, "sent": [], "would": ["OUTP OFF", "OUTP? (must read OFF)"]}))
        } else {
            psu::safe_state(l, timer)
        };
    }
    let for_s = psu::on_seconds(args, lim)?;
    if dry {
        return psu::plan_on(l, lim, for_s);
    }
    if !confirmed {
        return Err(format!(
            "bench_psu_output on drives whatever is connected to {:?}; call it with confirm_load_connected: true only when the person at the bench has said the load is connected and may be driven (dry_run: true shows the plan)",
            inst.name
        ));
    }
    let (serial, baud) = (inst.serial.clone().unwrap_or_default(), inst.baud);
    psu::output_on(l, lim, for_s, timer, move || Link::serial(&serial, baud))
}

/// Every tool this server can offer, as listed for a bench with each driver configured at the top
/// tier. No hardware is touched. The manual's argument tables and its tests read the schemas here.
pub(crate) fn all_tool_defs() -> Vec<Tool> {
    // [@ANCHOR: bench_mcp_main_all_tool_defs]
    // The instruments this file owns, then one sample entry per module.
    let own = r#""scope":{"driver":"siglent_sds","tier":"full","host":"127.0.0.1"},
        "psu":{"driver":"atm6301","tier":"full","serial":"/dev/null"},
        "vna":{"driver":"vnwa_open","tier":"full"},
        "blade":{"driver":"bladerf","tier":"full"},
        "lime":{"driver":"limesdr","tier":"full"}"#;
    // A transmit attestation lapses after a year, so a sample carries today's date and not a fixed one.
    let today = radioctl::stations::now_local().0;
    let samples: Vec<String> = MODULES
        .iter()
        .map(|m| m.sample.replace("TODAY", &today))
        .collect();
    let bench = config::parse(&format!(
        r#"{{"instruments":{{{own},{}}}}}"#,
        samples.join(",")
    ))
    .expect("the all-instruments bench configuration parses");
    tool_defs(&bench)
}

fn tool_defs(insts: &[Instrument]) -> Vec<Tool> {
    // [@ANCHOR: bench_mcp_main_tool_defs]
    let tools: Vec<Tool> = TOOLS
        .iter()
        .filter(|t| t.name == "bench_list" || insts.iter().any(|i| t.kinds.contains(&i.kind) && i.tier >= t.tier))
        .map(|t| {
            let schema = json!({"type": "object", "properties": serde_json::from_str::<Value>(t.props).unwrap(), "required": t.required});
            let Value::Object(schema) = schema else { unreachable!() };
            Tool::new(t.name, format!("[{:?}] {}", t.tier, t.desc), Arc::new(schema))
        })
        .chain(MODULES.iter().flat_map(|m| (m.tool_defs)(insts)))
        .chain(manual::tool_defs())
        .map(with_device_property)
        .collect();
    manual::with_pointers(tools)
}

/// Adds the `device` argument next to `instrument` in the schema of a tool that takes one.
pub(crate) fn with_device_property(mut tool: Tool) -> Tool {
    // [@ANCHOR: bench_mcp_main_device_property]
    let mut schema = (*tool.input_schema).clone();
    if let Some(Value::Object(p)) = schema.get_mut("properties") {
        if p.contains_key("instrument")
            && !p.contains_key("device")
            && !tool.name.starts_with("bench_manual_")
        {
            p.insert("device".into(), json!({"type": "string", "description": "the name of the instrument instance to use (same as instrument); required when several fit"}));
        }
    }
    tool.input_schema = Arc::new(schema);
    tool
}

struct BenchServer {
    insts: Arc<Vec<Instrument>>,
}

impl ServerHandler for BenchServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
            .with_server_info(Implementation::new("bench_mcp", env!("CARGO_PKG_VERSION")))
            .with_instructions("Bench test equipment. Use bench_list for the instruments; tools above an instrument's tier are refused. The manual is in this server: start with bench_manual_index, bench_manual_search or bench_manual_for_tool (the same pages are MCP resources bench-manual://<path>).")
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        Ok(ListToolsResult {
            tools: tool_defs(&self.insts),
            ..Default::default()
        })
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        manual::list_resources()
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpError> {
        manual::read_resource(&request.uri)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        // [@ANCHOR: bench_mcp_main_call_tool]
        let name = request.name.to_string();
        let args = Value::Object(request.arguments.unwrap_or_default());
        let insts = self.insts.clone();
        // The instruments are blocking peers, so keep them off the async runtime threads.
        let out = tokio::task::spawn_blocking(move || call(&insts, &name, &args))
            .await
            .map_err(|e| McpError::internal_error(format!("tool task: {e}"), None))?;
        let result = match out {
            Ok(v) => CallToolResult::success(vec![ContentBlock::text(
                serde_json::to_string_pretty(&v).unwrap(),
            )]),
            Err(e) => CallToolResult::error(vec![ContentBlock::text(e)]),
        };
        Ok(result.into())
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // [@ANCHOR: bench_mcp_main_serve]
    // The root helper of the USB hub tools: `sudo -n bench_mcp --usb-priv <operation> ...`; it takes no config and serves no MCP.
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.first().map(|a| a.as_str()) == Some(usb_hub::privileged::FLAG) {
        std::process::exit(usb_hub::privileged::main(&argv[1..]));
    }
    // The transmit watchdog of the radioctl tools: this program run again, with the rig's radioctld address and a deadline.
    if argv.first().map(|a| a.as_str()) == Some(radioctl::guard::FLAG) {
        std::process::exit(radioctl::guard::main(&argv[1..]));
    }
    let insts = Arc::new(config::load()?);
    // Runs of a server that died while they were active are marked lost and their instruments put in a safe state.
    procedure::recover(&insts);
    let for_signal = insts.clone();
    // A termination signal releases a keyed rig and stops the daemons this server started, then exits.
    tokio::spawn(async {
        use tokio::signal::unix::{signal, SignalKind};
        let (Ok(mut term), Ok(mut int)) = (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
        ) else {
            return;
        };
        tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
        let _ = tokio::task::spawn_blocking(move || shutdown_all(&for_signal)).await;
        std::process::exit(143);
    });
    let service = BenchServer {
        insts: insts.clone(),
    }
    .serve(stdio())
    .await?;
    let ended = service.waiting().await;
    // Whatever way the connection ended, stop what this server started.
    shutdown_all(&insts);
    ended?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests [@ANCHOR: bench_mcp_main_shutdown_all]
    // Tests [@ANCHOR: bench_mcp_main_shutdown_only]
    #[test]
    fn shutdown_all_with_nothing_running_returns() {
        let none = std::path::Path::new("/nonexistent/bench_mcp_shutdown_test");
        shutdown_only(&[], "no_such_rig_", Some(none));
        shutdown_only(&insts(), "no_such_rig_", Some(none));
    }

    fn insts() -> Vec<Instrument> {
        config::parse(
            r#"{"instruments":{"scope":{"driver":"siglent_sds","host":"127.0.0.1"},
            "psu":{"driver":"atm6301","tier":"read_config","serial":"/dev/null"}}}"#,
        )
        .unwrap()
    }

    // Tests [@ANCHOR: bench_mcp_main_psu_exit_off]
    #[test]
    fn a_supply_switched_on_by_this_process_is_switched_off_at_exit() {
        let cfg = config::parse(
            r#"{"instruments":{"used":{"driver":"atm6301","tier":"full","serial":"/dev/null"},
            "idle":{"driver":"atm6301","tier":"full","serial":"/dev/zero"}}}"#,
        )
        .unwrap();
        let dev = example::testkit::FakeDevice::start(|c| match c {
            "OUTP?" => Some("OFF".to_string()),
            _ => None,
        });
        // An output command was issued for `used` only.
        psu_timer("used", instrument_lock("used"))
            .generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let opened = std::sync::Mutex::new(Vec::new());
        let open = dev.link();
        let r = switch_off_supplies(&cfg, |i| {
            opened.lock().unwrap().push(i.name.clone());
            open()
        });
        assert_eq!(*opened.lock().unwrap(), ["used"]);
        assert!(r.len() == 1 && r[0].1.is_ok(), "{r:?}");
        assert!(dev.received().iter().any(|c| c == "OUTP OFF"));
    }

    #[test]
    fn tool_schemas_parse_and_dangerous_tools_are_tiered() {
        assert!(TOOLS
            .iter()
            .all(|t| serde_json::from_str::<Value>(t.props).is_ok()));
        let cal = TOOLS
            .iter()
            .find(|t| t.name == "bench_scope_self_cal")
            .unwrap();
        assert_eq!(cal.tier, Tier::Full);
    }

    // Tests [@ANCHOR: bench_mcp_pick]
    #[test]
    fn instrument_is_picked_by_name_or_by_being_the_only_fit() {
        let v = insts();
        let t = |n| TOOLS.iter().find(|t| t.name == n).unwrap();
        assert_eq!(
            pick(&v, t("bench_capture"), &json!({})).unwrap().name,
            "scope"
        );
        assert_eq!(
            pick(&v, t("bench_psu_output"), &json!({})).unwrap().name,
            "psu"
        );
        assert!(pick(&v, t("bench_status"), &json!({}))
            .unwrap_err()
            .contains("name the instrument"));
        assert!(pick(&v, t("bench_capture"), &json!({"instrument": "psu"})).is_err());
        assert!(pick(&v, t("bench_status"), &json!({"instrument": "nope"})).is_err());
    }

    #[test]
    fn only_tools_some_instrument_may_use_are_listed() {
        let names: Vec<String> = tool_defs(&insts())
            .iter()
            .map(|t| t.name.to_string())
            .collect();
        assert!(
            names.contains(&"bench_set".to_string())
                && names.contains(&"bench_psu_safe_state".to_string())
                && !names.contains(&"bench_psu_output".to_string())
        );
        assert!(!names.contains(&"bench_scope_self_cal".to_string()));
    }

    // Tests [@ANCHOR: bench_mcp_manual_searchindex_score]
    // Tests [@ANCHOR: bench_mcp_manual_call]
    // Tests [@ANCHOR: bench_mcp_manual_excerpt]
    // Tests [@ANCHOR: bench_mcp_manual_releases]
    // Tests [@ANCHOR: bench_mcp_config_instrument]
    #[test]
    fn the_vna_sweep_tool_is_listed_and_allowed_only_at_read_config() {
        let vna = |tier: &str| {
            config::parse(&format!(
                r#"{{"instruments":{{"vna":{{"driver":"vnwa_open","tier":"{tier}"}}}}}}"#
            ))
            .unwrap()
        };
        let listed = |v: &[Instrument]| tool_defs(v).iter().any(|t| t.name == "bench_vna_sweep");
        assert!(listed(&vna("read_config")));
        assert!(!listed(&vna("read_only")));
        let e = call(
            &vna("read_only"),
            "bench_vna_sweep",
            &json!({"start_hz": 10e6}),
        )
        .unwrap_err();
        assert!(e.contains("needs tier"), "{e}");
        // Nothing but the VNA's own tools apply to it: no SCPI tool reaches it.
        let e = call(&vna("full"), "bench_set", &json!({})).unwrap_err();
        assert!(e.contains("applies to no configured instrument"), "{e}");
        // And a bad sweep is refused before any hardware is touched.
        let e = call(
            &vna("read_config"),
            "bench_vna_sweep",
            &json!({"start_hz": 10e6, "points": 0}),
        )
        .unwrap_err();
        assert!(e.contains("points"), "{e}");
    }

    // Tests [@ANCHOR: bench_vna_power_cycle]
    #[test]
    fn the_power_cycle_tool_needs_a_hub_and_read_config_and_does_not_block_other_instruments() {
        let _evidence = crate::usb_hub::testkit::evidence_lock();
        let vna = |tier: &str, hub: &str| {
            config::parse(&format!(
                r#"{{"instruments":{{"vna":{{"driver":"vnwa_open","tier":"{tier}"{hub}}}}}}}"#
            ))
            .unwrap()
        };
        let e = call(&vna("read_only", ""), "bench_vna_power_cycle", &json!({})).unwrap_err();
        assert!(e.contains("needs tier"), "{e}");
        let e = call(&vna("read_config", ""), "bench_vna_power_cycle", &json!({})).unwrap_err();
        assert!(e.contains("no hub configured"), "{e}");
        // A hub that does not exist is a clear error from uhubctl, before anything else happens.
        let e = call(
            &vna("read_config", r#","hub":"9-9","hub_port":1"#),
            "bench_vna_power_cycle",
            &json!({"verify": false}),
        )
        .unwrap_err();
        assert!(e.contains("uhubctl off on hub 9-9"), "{e}");
        let e = call(
            &vna("read_config", r#","hub":"9-9","hub_port":1"#),
            "bench_vna_power_cycle",
            &json!({"verify": "yes"}),
        )
        .unwrap_err();
        assert!(e.contains("verify"), "{e}");
        // Each instrument has its own lock: a long VNA call does not hold up the scope or the supply.
        let held = instrument_lock("lock_test_vna");
        let _g = held.lock().unwrap();
        assert!(instrument_lock("lock_test_scope").try_lock().is_ok());
        assert!(instrument_lock("lock_test_psu").try_lock().is_ok());
        assert!(instrument_lock("lock_test_vna").try_lock().is_err());
    }

    // Tests [@ANCHOR: bench_mcp_main_tool_defs]
    #[test]
    fn every_vna_function_has_its_own_tool_at_read_config_and_none_reaches_other_instruments() {
        let _evidence = crate::usb_hub::testkit::evidence_lock();
        let vna = |tier: &str| {
            config::parse(&format!(r#"{{"instruments":{{"vna":{{"driver":"vnwa_open","tier":"{tier}"}},"psu":{{"driver":"atm6301","tier":"full","serial":"/dev/null"}}}}}}"#)).unwrap()
        };
        let names = [
            "bench_vna_sweep",
            "bench_vna_power_cycle",
            "bench_vna_generator_on",
            "bench_vna_generator_off",
            "bench_vna_generator_level",
            "bench_vna_generator_am",
            "bench_vna_generator_fm",
            "bench_vna_spectrum",
            "bench_vna_meter",
            "bench_vna_time_domain",
            "bench_vna_calibrate_measure",
            "bench_vna_calibrate_build",
        ];
        let listed = |v: &[Instrument]| {
            tool_defs(v)
                .iter()
                .map(|t| t.name.to_string())
                .collect::<Vec<_>>()
        };
        for n in names {
            assert!(listed(&vna("read_config")).contains(&n.to_string()), "{n}");
            assert!(
                !listed(&vna("read_only")).contains(&n.to_string()),
                "{n} listed at read_only"
            );
            let spec = TOOLS.iter().find(|t| t.name == n).unwrap();
            assert_eq!(spec.tier, Tier::ReadConfig, "{n}");
            assert_eq!(spec.kinds, &[Kind::Vna], "{n}");
            let e = call(&vna("read_only"), n, &json!({})).unwrap_err();
            assert!(e.contains("needs tier"), "{n}: {e}");
        }
    }

    // Tests [@ANCHOR: bench_mcp_main_call]
    #[test]
    fn a_nanovna_entry_is_a_vna_behind_the_same_tools_with_typed_errors() {
        let nano = |tier: &str| {
            config::parse(&format!(r#"{{"instruments":{{"nano":{{"driver":"nanovna","tier":"{tier}","serial":"/dev/serial/by-id/absent-nanovna"}}}}}}"#)).unwrap()
        };
        assert_eq!(nano("full")[0].kind, Kind::Vna);
        let listed: Vec<String> = tool_defs(&nano("read_config"))
            .iter()
            .map(|t| t.name.to_string())
            .collect();
        assert!(
            listed.contains(&"bench_vna_sweep".to_string())
                && listed.contains(&"bench_vna_generator_am".to_string())
        );
        let e = call(
            &nano("read_only"),
            "bench_vna_sweep",
            &json!({"start_hz": 1e6, "stop_hz": 2e6}),
        )
        .unwrap_err();
        assert!(e.contains("needs tier"), "{e}");
        let e = call(
            &nano("read_config"),
            "bench_vna_sweep",
            &json!({"start_hz": 1e6, "stop_hz": 2e6}),
        )
        .unwrap_err();
        assert!(e.starts_with("device not present"), "{e}");
        let e = call(&nano("read_config"), "bench_vna_generator_am", &json!({})).unwrap_err();
        assert!(e.starts_with("not supported by this instrument"), "{e}");
        let e = call(&nano("read_only"), "bench_identify", &json!({})).unwrap_err();
        assert!(e.starts_with("device not present"), "{e}");
        assert!(config::parse(r#"{"instruments":{"n":{"driver":"nanovna"}}}"#).is_err());
        // The vnwa_open default is unchanged.
        let v = config::parse(r#"{"instruments":{"v":{"driver":"vnwa_open"}}}"#).unwrap();
        assert_eq!(v[0].nanovna, crate::nanovna::Config::default());
    }

    // Tests [@ANCHOR: bench_mcp_config_flatten]
    // Tests [@ANCHOR: bench_mcp_config_shared_claims]
    #[test]
    fn groups_of_named_instances_load_and_two_claims_on_one_device_are_refused() {
        let p = |body: &str| config::parse(&format!(r#"{{"instruments":{{{body}}}}}"#));
        let v = p(r#""vna":{"vnwa":{"driver":"vnwa_open","tier":"full"},"nano":{"driver":"nanovna","serial":"/dev/null"}},"psu":{"driver":"atm6301","serial":"/dev/zero"}"#).unwrap();
        assert_eq!(
            v.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(),
            ["psu", "nano", "vnwa"]
        );
        // The old single-object form still names the instance by its key.
        assert_eq!(p(r#""vna":{"driver":"vnwa_open"}"#).unwrap()[0].name, "vna");
        // Names are unique across groups and plain entries; /dev/null is claimed by one instance only.
        assert!(p(
            r#""a":{"x":{"driver":"vnwa_open"}},"x":{"driver":"atm6301","serial":"/dev/null"}"#
        )
        .unwrap_err()
        .contains("unique"));
        let e = p(r#""n1":{"driver":"nanovna","serial":"/dev/null"},"psu":{"driver":"atm6301","serial":"/dev/null"}"#).unwrap_err();
        assert!(e.contains("both claim the serial port"), "{e}");
        let dir = crate::testdir::TestDir::new("bench_alias");
        let alias = dir.join("alias");
        let _ = std::fs::remove_file(&alias);
        std::os::unix::fs::symlink("/dev/null", &alias).unwrap();
        let e = p(&format!(r#""n1":{{"driver":"nanovna","serial":"/dev/null"}},"n2":{{"driver":"nanovna","serial":{:?}}}"#, alias.display().to_string())).unwrap_err();
        assert!(e.contains("both claim"), "{e}");
        std::fs::remove_dir_all(&dir).ok();
        assert!(
            p(r#""a":{"driver":"vnwa_open"},"b":{"driver":"vnwa_open"}"#)
                .unwrap_err()
                .contains("VNWA")
        );
        let hub = |h: u8| format!(r#""hub":"3-2","hub_port":{h}"#);
        assert!(p(&format!(
            r#""a":{{"driver":"vnwa_open",{}}},"b":{{"driver":"nanovna","serial":"/dev/zero",{}}}"#,
            hub(2),
            hub(2)
        ))
        .unwrap_err()
        .contains("hub 3-2 port 2"));
        assert!(p(&format!(
            r#""a":{{"driver":"vnwa_open",{}}},"b":{{"driver":"nanovna","serial":"/dev/zero",{}}}"#,
            hub(2),
            hub(3)
        ))
        .is_ok());
        assert!(p(r#""s1":{"driver":"siglent_sds","host":"10.0.0.5"},"s2":{"driver":"siglent_sds","host":"10.0.0.5"}"#).unwrap_err().contains("scope at 10.0.0.5"));
    }

    // Tests [@ANCHOR: bench_mcp_main_device_arg]
    // Tests [@ANCHOR: bench_mcp_main_survey]
    // Tests [@ANCHOR: bench_mcp_main_device_property]
    // Tests [@ANCHOR: bench_mcp_main_call]
    // Tests [@ANCHOR: bench_mcp_gla_tests_fake]
    #[test]
    fn two_vnas_are_driven_at_once_by_device_name_each_with_its_own_tier() {
        use crate::nanovna::testkit::{Fake, PtyServer};
        // Each fake holds its data reply until the other is also in one: serial calls would hang here.
        let gate = Some(std::sync::Arc::new(std::sync::Barrier::new(2)));
        let a = PtyServer::start(Fake {
            offset: 0.25,
            gate: gate.clone(),
            ..Fake::new()
        });
        let b = PtyServer::start(Fake {
            offset: -0.25,
            gate,
            ..Fake::new()
        });
        let cfg = format!(
            r#"{{"instruments":{{"vna":{{"first":{{"driver":"nanovna","tier":"read_config","serial":{:?},"settle_ms":0}},"second":{{"driver":"nanovna","tier":"read_config","serial":{:?},"settle_ms":0}},"viewer":{{"driver":"nanovna","tier":"read_only","serial":"/dev/zero"}},"unit":{{"driver":"vnwa_open","tier":"read_config"}}}}}}}}"#,
            a.path, b.path
        );
        let v = config::parse(&cfg).unwrap();
        let sweep = json!({"start_hz": 1e6, "stop_hz": 3e6, "points": 3});
        let with = |d: &str| {
            let mut x = sweep.clone();
            x["device"] = json!(d);
            x
        };
        // Several fit and none is named: nothing is touched and the names are listed.
        let e = call(&v, "bench_vna_sweep", &sweep).unwrap_err();
        assert!(
            e.contains("name the instrument") && e.contains("first, second"),
            "{e}"
        );
        let e = call(&v, "bench_vna_sweep", &with("third")).unwrap_err();
        assert!(
            e.contains("no instrument named") && e.contains("configured: first"),
            "{e}"
        );
        let mut both = with("first");
        both["instrument"] = json!("second");
        assert!(call(&v, "bench_vna_sweep", &both)
            .unwrap_err()
            .contains("differ"));
        // Per-instance tier.
        assert!(call(&v, "bench_vna_sweep", &with("viewer"))
            .unwrap_err()
            .contains("needs tier"));
        // Both at once: each fake's data reply waits for the other's (a barrier), so serial calls would hang.
        let (v1, v2) = (v.clone(), v.clone());
        let (s1, s2) = (with("first"), with("second"));
        let h1 = std::thread::spawn(move || call(&v1, "bench_vna_sweep", &s1));
        let h2 = std::thread::spawn(move || call(&v2, "bench_vna_sweep", &s2));
        let (r1, r2) = (h1.join().unwrap().unwrap(), h2.join().unwrap().unwrap());
        let s11 = |r: &Value| r["rows"][0]["s11_db"].as_f64().unwrap();
        assert!(
            (s11(&r1) - s11(&r2)).abs() > 0.1,
            "{} {}",
            s11(&r1),
            s11(&r2)
        );
        // The absent VNWA fails cleanly while the others answer; identify lists every instance.
        let e = call(&v, "bench_vna_sweep", &with("unit"));
        if !vnwa_open::power::unit_present() {
            assert!(e.unwrap_err().starts_with("device not present"));
        }
        let all = call(&v, "bench_identify", &json!({})).unwrap();
        let rows = all["instruments"].as_array().unwrap();
        assert_eq!(rows.len(), 4);
        let state = |n: &str| {
            rows.iter().find(|r| r["name"] == n).unwrap()["state"]
                .as_str()
                .unwrap()
                .to_string()
        };
        assert_eq!(
            (
                state("first").as_str(),
                state("second").as_str(),
                state("unit").as_str()
            ),
            ("ok", "ok", "ok")
        );
        assert_eq!(state("viewer"), "error");
        let one = call(&v, "bench_identify", &json!({"device": "second"})).unwrap();
        assert!(one["idn"].as_str().unwrap().contains("NanoVNA"));
        // `device` is in the schema of the tools that take `instrument`, and not in the manual search.
        let defs = tool_defs(&v);
        let has = |t: &str| {
            defs.iter().find(|x| x.name == t).unwrap().input_schema["properties"]
                .get("device")
                .is_some()
        };
        assert!(has("bench_vna_sweep") && has("bench_identify") && !has("bench_manual_search"));
    }

    // Tests [@ANCHOR: bench_mcp_main_psu_output]
    // Tests [@ANCHOR: bench_mcp_main_psu_timer]
    // Tests [@ANCHOR: bench_mcp_sa_testkit_fake_device]
    // Tests [@ANCHOR: bench_mcp_sdr_limits_type]
    // Tests [@ANCHOR: bench_mcp_psu_limits]
    // Tests [@ANCHOR: bench_mcp_nanovna_limits]
    #[test]
    fn psu_output_needs_confirmation_honours_dry_run_and_switches_off_by_the_safe_state() {
        use crate::example::testkit::FakeDevice;
        let dev = FakeDevice::start(|c| match c {
            "VOLT?" => Some("3.3".into()),
            "CURR?" => Some("0.5".into()),
            "OUTP?" => Some("OFF".into()),
            c if c.ends_with('?') => Some("0".into()),
            _ => None,
        });
        let v = insts();
        let psu_inst = v.iter().find(|i| i.name == "psu").unwrap();
        let lim = psu::Limits {
            max_volts: 5.5,
            max_amps: 1.0,
            max_on_s: 600.0,
        };
        let timer = psu_timer("main_test_psu", Arc::new(Mutex::new(())));
        assert!(Arc::ptr_eq(
            &timer.generation,
            &psu_timer("main_test_psu", Arc::new(Mutex::new(()))).generation
        ));
        let mut l = dev.link()().unwrap();
        let e = psu_output(psu_inst, &mut l, &json!({"on": true}), &lim, &timer).unwrap_err();
        assert!(e.contains("confirm_load_connected"), "{e}");
        let e = psu_output(
            psu_inst,
            &mut l,
            &json!({"on": true, "dry_run": "yes"}),
            &lim,
            &timer,
        )
        .unwrap_err();
        assert!(e.contains("dry_run"), "{e}");
        let e = psu_output(
            psu_inst,
            &mut l,
            &json!({"on": true, "for_s": 9999, "confirm_load_connected": true}),
            &lim,
            &timer,
        )
        .unwrap_err();
        assert!(e.contains("max_on_s"), "{e}");
        let d = psu_output(
            psu_inst,
            &mut l,
            &json!({"on": true, "dry_run": true}),
            &lim,
            &timer,
        )
        .unwrap();
        assert_eq!(d["dry_run"], true);
        let d = psu_output(
            psu_inst,
            &mut l,
            &json!({"on": false, "dry_run": true}),
            &lim,
            &timer,
        )
        .unwrap();
        assert_eq!(d["dry_run"], true);
        assert!(
            !dev.received()
                .iter()
                .any(|c| c.starts_with("OUTP ") && !c.ends_with('?')),
            "{:?}",
            dev.received()
        );
        let off = psu_output(psu_inst, &mut l, &json!({"on": false}), &lim, &timer).unwrap();
        assert_eq!(off["verified"], true);
    }

    // Tests [@ANCHOR: bench_mcp_main_call]
    // Tests [@ANCHOR: bench_mcp_main_all_tool_defs]
    #[test]
    fn every_module_row_routes_its_own_tools_and_the_tables_are_sorted() {
        let all = all_tool_defs();
        let names: Vec<&str> = all.iter().map(|t| t.name.as_ref()).collect();
        for m in MODULES {
            assert!(
                m.prefix.starts_with("bench_") && m.prefix.ends_with('_'),
                "{}",
                m.prefix
            );
            let own: Vec<&&str> = names.iter().filter(|n| n.starts_with(m.prefix)).collect();
            assert!(
                !own.is_empty(),
                "{}: the sample entry lists none of its tools",
                m.prefix
            );
            // The rows are the only routes: no other module claims the same tools.
            for n in own {
                let claimants = MODULES.iter().filter(|o| n.starts_with(o.prefix)).count();
                assert_eq!(claimants, 1, "{n}");
            }
        }
        assert!(
            MODULES.windows(2).all(|w| w[0].prefix < w[1].prefix),
            "MODULES is alphabetical"
        );
        let drivers = config::driver_names();
        assert!(
            drivers.windows(2).all(|w| w[0] < w[1]),
            "DRIVER_KINDS is alphabetical"
        );
        // A routed tool reaches its module: with no instrument configured the module says so, not "unknown tool".
        let e = call(&insts(), "bench_radioctl_status", &json!({})).unwrap_err();
        assert!(!e.contains("unknown tool"), "{e}");
        let e = call(&insts(), "bench_no_such_thing", &json!({})).unwrap_err();
        assert!(e.contains("unknown tool"), "{e}");
    }

    #[test]
    fn higher_tier_calls_are_refused_by_the_server() {
        let e = call(
            &insts(),
            "bench_scope_self_cal",
            &json!({"confirm_inputs_disconnected": true}),
        )
        .unwrap_err();
        assert!(e.contains("needs tier"), "{e}");
        let e = call(&insts(), "bench_psu_output", &json!({"on": true})).unwrap_err();
        assert!(e.contains("needs tier Full"), "{e}");
    }

    // Tests [@ANCHOR: bench_mcp_main_connect]
    #[test]
    fn a_scope_connects_over_tcp_and_a_supply_over_serial_and_other_kinds_have_no_scpi_link() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut v = insts();
        let scope = v.iter().position(|i| i.name == "scope").unwrap();
        let psu = v.iter().position(|i| i.name == "psu").unwrap();
        v[scope].port = port;
        // The scope is checked with *IDN? when it is connected.
        let server = std::thread::spawn(move || {
            use std::io::{BufRead, Write};
            let (mut s, _) = listener.accept().unwrap();
            let mut line = String::new();
            std::io::BufReader::new(s.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            assert_eq!(line.trim(), "*IDN?");
            s.write_all(b"ACME,SCOPE,1,2\n").is_ok()
        });
        assert!(connect(&v[scope]).is_ok());
        assert!(server.join().unwrap());
        // The supply's serial path is opened (here a path with no device behind it).
        v[psu].serial = Some("/nonexistent/ttyUSB9".into());
        let e = connect(&v[psu]).err().unwrap();
        assert!(e.starts_with("open /nonexistent/ttyUSB9"), "{e}");
        v[psu].kind = Kind::Audio;
        let e = connect(&v[psu]).err().unwrap();
        assert!(e.contains("have no SCPI link"), "{e}");
    }

    // Tests [@ANCHOR: bench_mcp_main_connect]
    // Tests [@ANCHOR: bench_mcp_config_connect_waits]
    // Tests [@ANCHOR: bench_mcp_fake_scope_state]
    #[test]
    fn a_scope_holding_a_dead_session_is_waited_out_for_as_long_as_connect_waits_s_says() {
        let fake = crate::fake_scope::FakeScope::start_with(crate::fake_scope::Opts {
            stale_for: std::time::Duration::from_millis(700),
            ..Default::default()
        });
        let mut v = insts();
        let scope = v.iter().position(|i| i.name == "scope").unwrap();
        v[scope].port = fake.port;
        // No pause: the first attempt is reset and the NO-GO carries the evidence.
        v[scope].connect_waits_s = vec![];
        let e = connect(&v[scope]).err().unwrap();
        assert!(e.starts_with("NO-GO:") && e.contains("State: "), "{e}");
        // Pauses that add up to more than the idle time: the scope answers on a later attempt.
        v[scope].connect_waits_s = vec![0.3, 0.3, 0.3];
        assert!(connect(&v[scope]).is_ok());
    }

    // Tests [@ANCHOR: bench_mcp_main_instrument_lock]
    #[test]
    fn one_lock_per_instrument_name_is_shared_by_every_caller() {
        let a = instrument_lock("lock_test_a");
        assert!(Arc::ptr_eq(&a, &instrument_lock("lock_test_a")));
        assert!(!Arc::ptr_eq(&a, &instrument_lock("lock_test_b")));
        // A second caller for the same name waits for the first.
        let g = a.lock().unwrap();
        let again = instrument_lock("lock_test_a");
        assert!(again.try_lock().is_err());
        drop(g);
        assert!(again.try_lock().is_ok());
    }

    // Tests [@ANCHOR: bench_mcp_main_out_dir]
    // Tests [@ANCHOR: bench_mcp_main_out_dir_for]
    #[test]
    fn the_output_directory_is_the_configured_one_or_a_default_and_is_created() {
        // Never sets BENCH_MCP_OUT: the sa tests read it concurrently (this test used to set and remove it).
        let dir = crate::testdir::TestDir::new("bench_mcp_out");
        let sub = dir.join("nested");
        let got = out_dir_for(Some(sub.clone().into_os_string()));
        assert_eq!(got, sub);
        assert!(sub.is_dir());
        std::fs::remove_dir_all(&dir).ok();
        // Tests [@ANCHOR: bench_mcp_main_product_default_out_dir]
        // Tests [@ANCHOR: bench_mcp_main_default_out_dir]
        let product = product_default_out_dir();
        assert_eq!(product.file_name().unwrap(), "bench_mcp");
        assert_ne!(product.parent(), Some(std::env::temp_dir().as_path()));
        assert_eq!(out_dir_for(None), testdir::process_dir());
    }

    // Tests [@ANCHOR: bench_mcp_main_ensure_private_dir]
    #[test]
    fn the_default_directory_is_made_private_and_a_loose_one_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let base = crate::testdir::TestDir::new("bench_mcp_private");
        let d = base.join("a/state");
        ensure_private_dir(&d).expect("created");
        let mode = std::fs::metadata(&d).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        ensure_private_dir(&d).expect("again");
        for loose in [0o770, 0o707, 0o777] {
            std::fs::set_permissions(&d, std::fs::Permissions::from_mode(loose)).unwrap();
            let e = ensure_private_dir(&d).unwrap_err();
            assert!(e.contains("writable"), "{loose:o}: {e}");
        }
        // Owned by another user: /proc is root's.
        let e = ensure_private_dir(Path::new("/")).unwrap_err();
        assert!(e.contains("another user") || e.contains("writable"), "{e}");
    }
}
