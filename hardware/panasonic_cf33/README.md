# panasonic_cf33

Hardware support for the **Panasonic Toughbook CF-33**, a detachable 2-in-1 rugged tablet, on stock Debian 13
(trixie) with GNOME. Built and installed on a CF-33 (DMI product name `CF-33-1`, Core i7-7600U). Install it only
on a CF-33.

The CF-33 needs far less help than the older Panasonic convertibles in this tree: its touchscreen is a HID
multitouch panel, its brightness is the i915 `intel_backlight`, and it reports a firmware tablet-mode switch, so
GNOME's own drivers already do most of the work. This package adds only the glue:

* **Function hotkeys.** A `modules-load.d` file makes sure `panasonic_laptop` is loaded (it drives the volume
  and brightness function keys through `\_SB_.HKEY`). If an old `blacklist panasonic_laptop` file is present,
  the postinst moves it aside (it never deletes it).
* **Tablet mode and the on-screen keyboard.** The CF-33 reports a tablet-mode switch as the kernel's
  *Intel Virtual Switches* device, so `convertible-helper` picks it up with no profile: in tablet mode it turns on
  GNOME's on-screen keyboard (GNOME otherwise shows only the emoji key on a touch field), and when the machine is
  re-attached to its keyboard it resets the display to normal. GNOME and `iio-sensor-proxy` auto-rotate the
  built-in panel while the switch is on.
* **Power.** `convertible-power` sets performance on AC and battery saving on battery. The drop-in here
  (`/etc/tlp.d/20-panasonic-cf33.conf`, installed on a CF-33 only) sets the scaling governors for this CPU, which
  runs `intel_pstate` in active (HWP) mode, and keeps USB autosuspend off the touchscreen, pen, LTE modem, GNSS
  receiver, barcode scanner and NFC reader.
* **GNSS.** A udev rule gives the built-in u-blox 8 receiver (which appears as a CDC-ACM serial port) the stable
  name `/dev/gnss-ublox`. Point `gpsd` at it: `DEVICES="/dev/gnss-ublox"` in `/etc/default/gpsd`.

## Works with stock drivers (nothing to configure here)

| Feature | How |
|---|---|
| Display brightness | `intel_backlight` (i915); GNOME brightness slider and keys |
| Touchscreen | eGalax EXC3104 HID multitouch (`0eef:c07c`); GNOME rotates it with the display |
| Pen | Wacom ISD-V4 digitizer (`2d1f:0003`), `xserver-xorg-input-wacom` |
| Cameras | Bison UVC webcam (`5986:1120`), `uvcvideo` |
| Cellular | Sierra EM7455 LTE (`1199:9071`), ModemManager; add a mobile-broadband connection for your SIM |
| Barcode scanner | Intermec (`067e:0801`), a HID keyboard |
| Wi-Fi / Bluetooth | Intel 8265 (`iwlwifi`) / Intel Bluetooth |
| NFC | NXP PR533 (`1fc9:010b`); use `libnfc`/`neard` if you want it |

## Verified vs. not

Set up and verified on the CF-33 over SSH: the package installs and its dependencies resolve; `panasonic_laptop`
is loaded; `convertible-helper` runs as the user service and finds the *Intel Virtual Switches* tablet switch;
TLP applies the drop-in; ModemManager sees the EM7455; the `/dev/gnss-ublox` symlink appears.

**Not yet verified by hand on the hardware** (they need someone at the machine): that the tablet-mode switch
actually toggles when the keyboard is detached, that the display auto-rotates and the on-screen keyboard appears
in tablet mode, that the bezel buttons (A1/A2/rotation lock) do something useful, and the LTE data connection
with a live SIM. If GNOME does not auto-rotate while undocked, add an `[autorotate]` section to a
`convertible-helper` profile (see `../convertible_helper`): `iio-name = dev_rotation` with `flip-x`/`flip-y`
fitted by eye.

Licence: GPL-3.0-or-later.
