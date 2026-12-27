# Amplifier key line on the CM6646 interface

An amplifier's key line (its T/R relay) follows one rig's keying, from the host, over the CM6646 USB rig interface's GPIO. Immediate: the line asserts with the rig's key and releases with its unkey. A firmware-timed lead and tail come later with the interface's 8051 and change `KeyTiming`, not the channel.

### `pub trait AmpKey` [@ANCHOR: radioctl:radioctl_core_amp_key]

An amplifier key line that follows one rig, set in `RigOptions::amp_key`. `set_key(true)` is called before a transmitting command is sent (never when the transmit gate is closed, since the command will be refused); if it fails the command is refused and the rig is not keyed. `set_key(false)` is called only once the rig is known to be unkeyed, so the amplifier is never released under RF.

### `async fn release_amp_key(shared: &Shared)` [@ANCHOR: radioctl:radioctl_core_rig_release_amp_key]

Releases the rig's amplifier key, if it has one. A release that fails is dropped: the line stays asserted, the safe side, and the next unkey tries again. Called after an unkey the rig answered, after the actor's own fail-closed unkey (watchdog, link restored, actor stopping) succeeded, after a refused transmit command, and at the end of a `SendCw`'s hold. A failed unkey leaves the line asserted. A rig unkeyed at its front panel is not seen here; the next unkey or the watchdog releases the line.

### `pub enum KeyTiming` [@ANCHOR: radioctl:radioctl_station_model_key_timing]

How a `ptt` channel is timed against the rig's keying; `immediate` (the default, no field to write) is the only one.

### `pub fn amp_key(&self, id: &ChannelId) -> Result<Arc<dyn AmpKey>, StationError>` [@ANCHOR: radioctl:radioctl_station_board_amp_key]

The `ptt` channel's line as the rig's amplifier key. It writes straight to the channel's driver, with no switching lock and no interlock, because the rig's handle calls it in the middle of keying. A channel that is not `ptt` is a configuration error.

### `struct ChannelAmpKey` [@ANCHOR: radioctl:radioctl_station_channel_amp_key]

The `AmpKey` the switchboard hands out: `set_key` writes the channel's line on its driver; a driver error is returned as a `LinkDown` rig error.

### `pub struct Cm6646Bank` [@ANCHOR: radioctl:radioctl_station_cm6646_bank]

The CM6646's seven GPIO lines (0 to 6) as a channel driver, on a `HidGpio` device. It keeps the levels it wrote and writes one line at a time. Every line starts low. The bytes of the HID report belong to the `HidGpio` implementation; none ships, because the datasheet's HID GPIO command is not among the manuals.

### `pub fn new(device: Arc<dyn HidGpio>) -> Cm6646Bank` [@ANCHOR: radioctl:radioctl_station_cm6646_bank_new]

A bank on `device`. Nothing is written until a line is.

### `fn set(&self, line: u32, on: bool) -> Result<(), StationError>` [@ANCHOR: radioctl:radioctl_station_cm6646_bank_set]

Writes one line through the device and then records its level. A line above 6 is a configuration error; a device error is returned and the record is unchanged.

### `fn write_line(&self, line: u32, on: bool)` [@ANCHOR: radioctl:radioctl_station_cm6646_write_line]

The `ChannelDriver` write: `set` on the bank.

### `fn read_line(&self, line: u32)` [@ANCHOR: radioctl:radioctl_station_cm6646_read_line]

The level last written; the interface's input report is not read, so the bank reports `can_read_back() == false`.

### `pub struct VirtualHidGpio` [@ANCHOR: radioctl:radioctl_station_cm6646_virtual_device]

A virtual interface for tests: it keeps the levels and every `(mask, levels)` write.

### `fn write_gpio(&self, mask: u8, levels: u8) -> Result<(), StationError>` [@ANCHOR: radioctl:radioctl_station_cm6646_virtual_write_gpio]

The virtual device's write: sets the lines in `mask` to the matching bits of `levels`, leaves the others alone, and appends `(mask, levels)` to the log that `writes()` returns. It never fails. A real device would fail when the USB link is gone, and the bank then returns that error without changing its record of the line.

### `pub fn hidraw_report(mask: u8, levels: u8) -> Result<[u8; 5], StationError>` [@ANCHOR: radioctl:radioctl_station_cm6646_hidraw_report]

The HID output report for the lines in `mask` at `levels`: report number 0, a zero byte, the output levels (only lines in the mask), the data-direction bits (1 = output), and the S/PDIF byte. It is the layout of the C-Media CM108 family; the CM6646 datasheet is not in the manuals. Only lines 0 to 3 are reachable, so a mask with a higher bit is a `Config` error until the CM6646's own layout is confirmed.

### `pub struct HidrawGpio` [@ANCHOR: radioctl:radioctl_station_cm6646_hidraw]

The interface's GPIO over a Linux hidraw node. Each write is one output report written to the node; the interface keeps the levels of lines a report does not name.

### `pub fn open(path: &Path) -> Result<HidrawGpio, StationError>` [@ANCHOR: radioctl:radioctl_station_cm6646_hidraw_open]

Opens the node (`/dev/hidrawN`) write-only and writes nothing. A node that cannot be opened is a `Driver` error naming the path.

### `fn write_gpio(&self, mask: u8, levels: u8) -> Result<(), StationError>` [@ANCHOR: radioctl:radioctl_station_cm6646_hidraw_write_gpio]

Builds the report with `hidraw_report` and writes it whole. A line out of reach or a failed write is an error, and the bank then leaves its record of the line unchanged.
