# Transverter bands (`transverter` module)

A transverter layer over any rig: on-air frequencies in, fundamentals to the rig, switches through a caller-supplied `SwitchPort`.

### `pub enum Direction` [@ANCHOR: radioctl:radioctl_core_transverter_direction]

Which of a band's two mappings applies: `Rx` or `Tx`.

### `pub struct Mapping` [@ANCHOR: radioctl:radioctl_core_transverter_mapping]

`on_air = ((F + a) * b) + c` in hertz, F being the rig's fundamental. Parameters are `f64`; results round to whole hertz.

### `pub fn Mapping::new(a, b, c) -> Result<Mapping, RigError>` [@ANCHOR: radioctl:radioctl_core_transverter_mapping_new]

Refuses `b == 0` and any non-finite parameter (`Rejected`). Negative `b` is an inverting converter.

### `pub fn Mapping::on_air(&self, Hz) -> Option<Hz>` [@ANCHOR: radioctl:radioctl_core_transverter_mapping_on_air]

The on-air frequency for a fundamental; `None` when it would be negative.

### `pub fn Mapping::fundamental(&self, Hz) -> Option<Hz>` [@ANCHOR: radioctl:radioctl_core_transverter_mapping_fundamental]

The inverse, `(on_air - c) / b - a`; `None` when negative.

### `pub struct SwitchAction` [@ANCHOR: radioctl:radioctl_core_transverter_switch_action]

A named switch and the state it takes while the band is active; the opposite state is set when the band is left.

### `pub trait SwitchPort` [@ANCHOR: radioctl:radioctl_core_transverter_switch_port]

The switch interface the relay implements over its device registry: `async fn set(&self, switch, on) -> Result<(), String>`. radioctl owns no switch drivers.

### `pub struct Band` [@ANCHOR: radioctl:radioctl_core_transverter_band]

One transverter band: name, on-air `min`/`max`, ordered switch actions, and separate `rx` and `tx` mappings.

### `pub fn Band::contains(&self, Hz) -> bool` [@ANCHOR: radioctl:radioctl_core_transverter_band_contains]

Whether an on-air frequency is inside the band, both edges included.

### `pub fn Band::fundamental_for(&self, Direction, Hz, (Hz, Hz)) -> Result<Hz, RigError>` [@ANCHOR: radioctl:radioctl_core_transverter_band_fundamental_for]

The fundamental to tune; `Rejected` when the on-air frequency is outside the band or the fundamental is outside the rig's range.

### `pub struct Transverter<S: SwitchPort>` [@ANCHOR: radioctl:radioctl_core_transverter_transverter]

A rig's bands, the active band and its switches.

### `pub fn Transverter::new(bands, switches, rig_range)` [@ANCHOR: radioctl:radioctl_core_transverter_new]

No band active; `rig_range` is `RigDescription::frequency_limits()`.

### `pub fn Transverter::active(&self) -> Option<&Band>` [@ANCHOR: radioctl:radioctl_core_transverter_active]

The active band.

### `pub fn Transverter::band_for(&self, Hz) -> Option<usize>` [@ANCHOR: radioctl:radioctl_core_transverter_band_for]

Index of the band holding an on-air frequency.

### `pub async fn Transverter::activate(&mut self, index)` [@ANCHOR: radioctl:radioctl_core_transverter_activate]

Leaves the current band and runs the new band's switch actions in order under `tx_switch::switching()`. A failing switch reverses those already set, leaves no band active and returns `Rejected` naming the switch.

### `pub async fn Transverter::deactivate(&mut self)` [@ANCHOR: radioctl:radioctl_core_transverter_deactivate]

Reverses the active band's switches in reverse order; the band stays active if one fails.

### `pub async fn Transverter::set_frequency(&self, &RigHandle, Vfo, Direction, Hz)` [@ANCHOR: radioctl:radioctl_core_transverter_set_frequency]

Sets a VFO to the fundamental for an on-air frequency; refused without an active band.

### `pub async fn Transverter::frequency(&self, &RigHandle, Vfo, Direction) -> Result<Hz, RigError>` [@ANCHOR: radioctl:radioctl_core_transverter_frequency]

Reads a VFO and returns its on-air frequency through the chosen mapping.

### `fn Band::mapping(&self, Direction) -> &Mapping` [@ANCHOR: radioctl:radioctl_core_transverter_band_mapping]

Picks the band's receive or transmit mapping.

### `async fn Transverter::leave(&mut self)` [@ANCHOR: radioctl:radioctl_core_transverter_leave]

Reverses the active band's switches in reverse order, trying all; the band stays active if any fails.
