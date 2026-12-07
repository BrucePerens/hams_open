// SPDX-License-Identifier: AGPL-3.0-or-later
//! Transverter bands against the virtual IC-7300 (no hardware) and fake switches.
#![allow(clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use radioctl_core::poll::PollConfig;
use radioctl_core::prelude::*;
use radioctl_core::transverter::{Band, Direction, Mapping, SwitchAction, SwitchPort, Transverter};
use radioctl_protocols::civ::CivEngine;
use radioctl_protocols::io::spawn_virtual_rig;
use radioctl_protocols::virtual_rig::VirtualRig;
use tokio::runtime::Handle;

#[derive(Clone, Default)]
struct FakeSwitches {
    log: Arc<Mutex<Vec<(String, bool)>>>,
    fail: Option<&'static str>,
}

impl SwitchPort for FakeSwitches {
    async fn set(&self, switch: &str, on: bool) -> Result<(), String> {
        if self.fail == Some(switch) && on {
            return Err("no answer".into());
        }
        self.log.lock().expect("log").push((switch.to_string(), on));
        Ok(())
    }
}

fn rig() -> (RigHandle, (Hz, Hz)) {
    let description = rigfile::load("icom-ic-7300")
        .expect("description")
        .description;
    let range = description.frequency_limits();
    let radio = VirtualRig::from_description(&description).expect("virtual rig");
    let (stream, _control) = spawn_virtual_rig(&Handle::current(), radio, Duration::ZERO);
    let options = RigOptions {
        poll: PollConfig {
            enabled: false,
            ..PollConfig::default()
        },
        ..RigOptions::default()
    };
    let handle = spawn_current(
        CivEngine::new(description).expect("engine"),
        stream,
        options,
    )
    .expect("spawn");
    (handle, range)
}

fn two_metre() -> Band {
    // 144-146 MHz on a 28 MHz IF: on_air = F + 116 MHz, transmit 1 kHz different to tell them apart.
    Band {
        name: "2m".into(),
        min: Hz(144_000_000),
        max: Hz(146_000_000),
        switches: vec![
            SwitchAction {
                switch: "xvtr".into(),
                on: true,
            },
            SwitchAction {
                switch: "bypass".into(),
                on: false,
            },
        ],
        rx: Mapping::new(0.0, 1.0, 116_000_000.0).expect("rx"),
        tx: Mapping::new(0.0, 1.0, 116_001_000.0).expect("tx"),
    }
}

// Tests [@ANCHOR: radioctl_core_transverter_mapping_new]
// Tests [@ANCHOR: radioctl_core_transverter_mapping]
#[test]
fn a_zero_or_non_finite_parameter_is_refused() {
    assert!(Mapping::new(0.0, 0.0, 0.0).is_err());
    assert!(Mapping::new(f64::NAN, 1.0, 0.0).is_err());
    assert!(Mapping::new(0.0, 1.0, f64::INFINITY).is_err());
    assert!(Mapping::new(0.0, -1.0, 0.0).is_ok());
}

// Tests [@ANCHOR: radioctl_core_transverter_mapping_on_air]
// Tests [@ANCHOR: radioctl_core_transverter_mapping_fundamental]
#[test]
fn the_mapping_and_its_inverse_round_trip() {
    let m = Mapping::new(1_000.0, 3.0, 5_000.0).expect("m");
    assert_eq!(m.on_air(Hz(10_000_000)), Some(Hz((10_001_000 * 3) + 5_000)));
    for f in [0u64, 1, 999_999, 28_100_000, 74_800_000] {
        let on_air = m.on_air(Hz(f)).expect("on air");
        assert_eq!(m.fundamental(on_air), Some(Hz(f)));
    }
    // An inverting converter: higher on-air means lower fundamental.
    let inv = Mapping::new(0.0, -1.0, 100_000_000.0).expect("inv");
    assert_eq!(inv.on_air(Hz(28_000_000)), Some(Hz(72_000_000)));
    assert_eq!(inv.fundamental(Hz(72_000_000)), Some(Hz(28_000_000)));
    assert!(inv.fundamental(Hz(72_000_000)) > inv.fundamental(Hz(73_000_000)));
    // Negative results are refused, not wrapped.
    assert_eq!(inv.on_air(Hz(200_000_000)), None);
    assert_eq!(m.fundamental(Hz(0)), None);
}

// Tests [@ANCHOR: radioctl_core_transverter_band]
// Tests [@ANCHOR: radioctl_core_transverter_band_contains]
// Tests [@ANCHOR: radioctl_core_transverter_band_fundamental_for]
#[test]
fn band_edges_and_the_rig_range_are_enforced() {
    let band = two_metre();
    let range = (Hz(30_000), Hz(74_800_000));
    assert_eq!(
        band.fundamental_for(Direction::Rx, Hz(144_000_000), range),
        Ok(Hz(28_000_000))
    );
    assert_eq!(
        band.fundamental_for(Direction::Tx, Hz(146_000_000), range),
        Ok(Hz(29_999_000))
    );
    for outside in [143_999_999, 146_000_001] {
        assert!(band
            .fundamental_for(Direction::Rx, Hz(outside), range)
            .is_err());
    }
    // The fundamental is outside the rig: refused at both edges of the rig's range.
    let narrow = (Hz(28_000_001), Hz(29_999_999));
    assert!(band
        .fundamental_for(Direction::Rx, Hz(144_000_000), narrow)
        .is_err());
    assert!(band
        .fundamental_for(Direction::Rx, Hz(146_000_000), narrow)
        .is_err());
    let exact = (Hz(28_000_000), Hz(30_000_000));
    assert!(band
        .fundamental_for(Direction::Rx, Hz(144_000_000), exact)
        .is_ok());
    assert!(band
        .fundamental_for(Direction::Rx, Hz(146_000_000), exact)
        .is_ok());
}

// Tests [@ANCHOR: radioctl_core_transverter_transverter]
// Tests [@ANCHOR: radioctl_core_transverter_new]
// Tests [@ANCHOR: radioctl_core_transverter_active]
// Tests [@ANCHOR: radioctl_core_transverter_band_for]
// Tests [@ANCHOR: radioctl_core_transverter_band_mapping]
// Tests [@ANCHOR: radioctl_core_transverter_leave]
// Tests [@ANCHOR: radioctl_core_transverter_activate]
// Tests [@ANCHOR: radioctl_core_transverter_deactivate]
// Tests [@ANCHOR: radioctl_core_transverter_switch_action]
// Tests [@ANCHOR: radioctl_core_transverter_switch_port]
#[tokio::test(start_paused = true)]
async fn activation_runs_the_switches_and_leaving_reverses_them() {
    let (_rig, range) = rig();
    let switches = FakeSwitches::default();
    let log = switches.log.clone();
    let mut xv = Transverter::new(vec![two_metre()], switches, range);
    assert_eq!(xv.band_for(Hz(145_000_000)), Some(0));
    assert_eq!(xv.band_for(Hz(14_000_000)), None);
    assert!(xv.active().is_none());
    xv.activate(0).await.expect("activate");
    assert_eq!(xv.active().map(|b| b.name.as_str()), Some("2m"));
    xv.deactivate().await.expect("deactivate");
    assert!(xv.active().is_none());
    assert_eq!(
        *log.lock().expect("log"),
        vec![
            ("xvtr".to_string(), true),
            ("bypass".to_string(), false),
            ("bypass".to_string(), true),
            ("xvtr".to_string(), false),
        ]
    );
    assert!(xv.activate(5).await.is_err());
}

#[tokio::test(start_paused = true)]
async fn a_failing_switch_leaves_no_band_active_and_undoes_the_earlier_ones() {
    let (_rig, range) = rig();
    let switches = FakeSwitches {
        fail: Some("bypass"),
        ..FakeSwitches::default()
    };
    let log = switches.log.clone();
    // "bypass" is set off in the action, so make the failing one the second "on" action.
    let mut band = two_metre();
    band.switches[1].on = true;
    let mut xv = Transverter::new(vec![band], switches, range);
    let err = xv.activate(0).await.expect_err("fails");
    assert!(err.detail.contains("bypass"), "{}", err.detail);
    assert!(xv.active().is_none());
    assert_eq!(
        *log.lock().expect("log"),
        vec![("xvtr".to_string(), true), ("xvtr".to_string(), false)]
    );
}

// Tests [@ANCHOR: radioctl_core_transverter_direction]
// Tests [@ANCHOR: radioctl_core_transverter_set_frequency]
// Tests [@ANCHOR: radioctl_core_transverter_frequency]
#[tokio::test(start_paused = true)]
async fn frequencies_are_set_and_read_in_on_air_terms_with_split_mappings() {
    let (rig, range) = rig();
    let mut xv = Transverter::new(vec![two_metre()], FakeSwitches::default(), range);
    // No band active: refused.
    assert!(xv
        .set_frequency(&rig, Vfo::A, Direction::Rx, Hz(145_000_000))
        .await
        .is_err());
    xv.activate(0).await.expect("activate");
    xv.set_frequency(&rig, Vfo::A, Direction::Rx, Hz(144_300_000))
        .await
        .expect("rx");
    xv.set_frequency(&rig, Vfo::B, Direction::Tx, Hz(144_300_000))
        .await
        .expect("tx");
    let a = rig
        .frequency(Vfo::A, Freshness::Fresh)
        .await
        .expect("a")
        .value;
    let b = rig
        .frequency(Vfo::B, Freshness::Fresh)
        .await
        .expect("b")
        .value;
    assert_eq!(a, Hz(28_300_000));
    assert_eq!(b, Hz(28_299_000));
    assert_eq!(
        xv.frequency(&rig, Vfo::A, Direction::Rx).await,
        Ok(Hz(144_300_000))
    );
    assert_eq!(
        xv.frequency(&rig, Vfo::B, Direction::Tx).await,
        Ok(Hz(144_300_000))
    );
    // Outside the band: refused and the rig is untouched.
    assert!(xv
        .set_frequency(&rig, Vfo::A, Direction::Rx, Hz(14_200_000))
        .await
        .is_err());
    assert_eq!(
        rig.frequency(Vfo::A, Freshness::Fresh)
            .await
            .expect("a")
            .value,
        Hz(28_300_000)
    );
}
