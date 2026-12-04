// SPDX-License-Identifier: AGPL-3.0-or-later
//! Transverter bands over any rig: the rig works on its fundamental (IF) frequency F and the band
//! maps it to the on-air frequency `((F + A) * B) + C`, separately for receive and transmit.
//! Activating a band runs its switch actions through a [`SwitchPort`] the caller supplies (the
//! relay's device registry); this crate owns no switch drivers. Parameters are `f64` and results
//! are rounded to whole hertz, so `B` may be a multiplier (3), `-1` (an inverting converter) or a
//! fraction.

use crate::error::{ErrorKind, RigError};
use crate::rig::{Freshness, RigHandle};
use crate::units::{Hz, Vfo};

// [@ANCHOR: radioctl_core_transverter_direction]
/// Which mapping applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// The receive mapping.
    Rx,
    /// The transmit mapping.
    Tx,
}

// [@ANCHOR: radioctl_core_transverter_mapping]
/// `on_air = ((F + a) * b) + c`, in hertz.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mapping {
    /// Added to the fundamental first.
    pub a: f64,
    /// The multiplier; never zero, negative for an inverting converter.
    pub b: f64,
    /// Added last.
    pub c: f64,
}

impl Mapping {
    // [@ANCHOR: radioctl_core_transverter_mapping_new]
    /// A mapping, refused when `b` is zero or any parameter is not finite.
    pub fn new(a: f64, b: f64, c: f64) -> Result<Mapping, RigError> {
        if !(a.is_finite() && b.is_finite() && c.is_finite()) || b == 0.0 {
            return Err(RigError::new(
                ErrorKind::Rejected,
                "transverter mapping needs finite A, B, C and B not zero",
            ));
        }
        Ok(Mapping { a, b, c })
    }

    // [@ANCHOR: radioctl_core_transverter_mapping_on_air]
    /// The on-air frequency for a fundamental; `None` when it is negative or out of range.
    pub fn on_air(&self, fundamental: Hz) -> Option<Hz> {
        to_hz(((fundamental.0 as f64 + self.a) * self.b) + self.c)
    }

    // [@ANCHOR: radioctl_core_transverter_mapping_fundamental]
    /// The fundamental for an on-air frequency (the inverse); `None` when it is negative.
    pub fn fundamental(&self, on_air: Hz) -> Option<Hz> {
        to_hz((on_air.0 as f64 - self.c) / self.b - self.a)
    }
}

fn to_hz(value: f64) -> Option<Hz> {
    let rounded = value.round();
    (rounded >= 0.0 && rounded < u64::MAX as f64).then_some(Hz(rounded as u64))
}

// [@ANCHOR: radioctl_core_transverter_switch_action]
/// One switch to set when a band is activated; the opposite is set when it is left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchAction {
    /// The switch's name in the caller's registry.
    pub switch: String,
    /// The state while the band is active.
    pub on: bool,
}

// [@ANCHOR: radioctl_core_transverter_switch_port]
/// The switches, supplied by the relay.
#[allow(async_fn_in_trait)]
pub trait SwitchPort {
    /// Sets a named switch; the error text is the device's failure.
    async fn set(&self, switch: &str, on: bool) -> Result<(), String>;
}

// [@ANCHOR: radioctl_core_transverter_band]
/// One transverter band.
#[derive(Debug, Clone, PartialEq)]
pub struct Band {
    /// A label.
    pub name: String,
    /// Lowest on-air frequency of the band.
    pub min: Hz,
    /// Highest on-air frequency of the band.
    pub max: Hz,
    /// Switch actions, run in order on activation and reversed (in reverse order) on leaving.
    pub switches: Vec<SwitchAction>,
    /// Receive mapping.
    pub rx: Mapping,
    /// Transmit mapping.
    pub tx: Mapping,
}

impl Band {
    // [@ANCHOR: radioctl_core_transverter_band_contains]
    /// Whether an on-air frequency is inside the band, edges included.
    pub fn contains(&self, on_air: Hz) -> bool {
        on_air >= self.min && on_air <= self.max
    }

    // [@ANCHOR: radioctl_core_transverter_band_mapping]
    fn mapping(&self, dir: Direction) -> &Mapping {
        match dir {
            Direction::Rx => &self.rx,
            Direction::Tx => &self.tx,
        }
    }

    // [@ANCHOR: radioctl_core_transverter_band_fundamental_for]
    /// The fundamental to tune for an on-air frequency, refused when the frequency is outside the
    /// band or the fundamental is outside `rig_range` (both edges inclusive).
    pub fn fundamental_for(
        &self,
        dir: Direction,
        on_air: Hz,
        rig_range: (Hz, Hz),
    ) -> Result<Hz, RigError> {
        if !self.contains(on_air) {
            return Err(RigError::new(
                ErrorKind::Rejected,
                format!("{} Hz is outside transverter band {}", on_air.0, self.name),
            ));
        }
        match self.mapping(dir).fundamental(on_air) {
            Some(f) if f >= rig_range.0 && f <= rig_range.1 => Ok(f),
            _ => Err(RigError::new(
                ErrorKind::Rejected,
                format!(
                    "{} Hz in band {} needs a fundamental outside the rig's range",
                    on_air.0, self.name
                ),
            )),
        }
    }
}

// [@ANCHOR: radioctl_core_transverter_transverter]
/// A rig's transverter bands, the active one, and the switches.
pub struct Transverter<S: SwitchPort> {
    bands: Vec<Band>,
    active: Option<usize>,
    switches: S,
    rig_range: (Hz, Hz),
}

impl<S: SwitchPort> Transverter<S> {
    // [@ANCHOR: radioctl_core_transverter_new]
    /// No band active; `rig_range` is the rig's own `(min, max)` (`RigDescription::frequency_limits`).
    pub fn new(bands: Vec<Band>, switches: S, rig_range: (Hz, Hz)) -> Transverter<S> {
        Transverter {
            bands,
            active: None,
            switches,
            rig_range,
        }
    }

    // [@ANCHOR: radioctl_core_transverter_active]
    /// The active band, if any.
    pub fn active(&self) -> Option<&Band> {
        self.active.map(|i| &self.bands[i])
    }

    // [@ANCHOR: radioctl_core_transverter_band_for]
    /// The band holding an on-air frequency.
    pub fn band_for(&self, on_air: Hz) -> Option<usize> {
        self.bands.iter().position(|b| b.contains(on_air))
    }

    // [@ANCHOR: radioctl_core_transverter_activate]
    /// Makes band `index` active: leaves the current band, then runs this band's switch actions
    /// while holding [`crate::tx_switch::switching`]. If a switch fails the ones already set are
    /// reversed, no band is active, and the error names the switch.
    pub async fn activate(&mut self, index: usize) -> Result<(), RigError> {
        if index >= self.bands.len() {
            return Err(RigError::new(
                ErrorKind::Rejected,
                "no such transverter band",
            ));
        }
        let _switching = crate::tx_switch::switching().await;
        self.leave().await?;
        let actions = self.bands[index].switches.clone();
        for (done, action) in actions.iter().enumerate() {
            if let Err(why) = self.switches.set(&action.switch, action.on).await {
                for undo in actions[..done].iter().rev() {
                    let _ = self.switches.set(&undo.switch, !undo.on).await;
                }
                return Err(RigError::new(
                    ErrorKind::Rejected,
                    format!("switch {} failed: {why}", action.switch),
                ));
            }
        }
        self.active = Some(index);
        Ok(())
    }

    // [@ANCHOR: radioctl_core_transverter_deactivate]
    /// Leaves the active band, reversing its switches.
    pub async fn deactivate(&mut self) -> Result<(), RigError> {
        let _switching = crate::tx_switch::switching().await;
        self.leave().await
    }

    // [@ANCHOR: radioctl_core_transverter_leave]
    /// Reverses the active band's switches (all are tried); the band stays active on a failure
    /// so the state is not claimed to be clean.
    async fn leave(&mut self) -> Result<(), RigError> {
        let Some(index) = self.active else {
            return Ok(());
        };
        let mut failed = None;
        for action in self.bands[index].switches.clone().iter().rev() {
            if let Err(why) = self.switches.set(&action.switch, !action.on).await {
                failed.get_or_insert(format!("switch {} failed: {why}", action.switch));
            }
        }
        if let Some(why) = failed {
            return Err(RigError::new(ErrorKind::Rejected, why));
        }
        self.active = None;
        Ok(())
    }

    fn active_band(&self) -> Result<&Band, RigError> {
        self.active()
            .ok_or_else(|| RigError::new(ErrorKind::Rejected, "no transverter band is active"))
    }

    // [@ANCHOR: radioctl_core_transverter_set_frequency]
    /// Sets a VFO so the rig is on `on_air` through the active band's mapping for `dir`
    /// (use `Tx` for the transmit VFO in split).
    pub async fn set_frequency(
        &self,
        rig: &RigHandle,
        vfo: Vfo,
        dir: Direction,
        on_air: Hz,
    ) -> Result<(), RigError> {
        let f = self
            .active_band()?
            .fundamental_for(dir, on_air, self.rig_range)?;
        rig.set_frequency(vfo, f).await
    }

    // [@ANCHOR: radioctl_core_transverter_frequency]
    /// A VFO's on-air frequency through the active band's mapping for `dir`.
    pub async fn frequency(
        &self,
        rig: &RigHandle,
        vfo: Vfo,
        dir: Direction,
    ) -> Result<Hz, RigError> {
        let band = self.active_band()?;
        let f = rig.frequency(vfo, Freshness::Fresh).await?.value;
        band.mapping(dir)
            .on_air(f)
            .ok_or_else(|| RigError::new(ErrorKind::Malformed, "fundamental maps below 0 Hz"))
    }
}
