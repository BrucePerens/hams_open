# lenovo_yoga_c940_14iil

A Debian package, `lenovo-yoga-c940-14iil-support`, for the **Lenovo Yoga C940-14IIL** (machine type 81Q9, Ice Lake
Core i7, BIOS AUCN59WW, DMI chassis type Convertible) on Debian 13 with GNOME. It follows the pattern of the other laptop
packages in `hardware/`. Settings are applied only when `/sys/class/dmi/id/product_version` begins with
`Lenovo Yoga C940-14IIL`.

It depends on `convertible-helper` (tablet mode, `../convertible_helper`), `convertible-power` (TLP and UPower,
`../convertible_power`; this replaces `power-profiles-daemon`), `grub-large-console` (`../grub_large_console`, readable GRUB
text). On this machine the package was installed with `dpkg --ignore-depends=grub-large-console`, because that package
rewrites GRUB (`update-grub`) and GRUB was off limits during the test; install `grub-large-console` and reboot to see it, and the Debian packages that make the hardware
work: `firmware-iwlwifi` (AX201 Wi-Fi), `firmware-intel-misc` (AX201 Bluetooth `ibt-19-32-4.sfi`), `firmware-sof-signed`
(Smart Sound DSP), `firmware-intel-graphics` (DMC), `alsa-ucm-conf`, `alsa-topology-conf`, `iio-sensor-proxy`, `bluez`. It
recommends `thermald`, `bolt`, `v4l-utils`, `fprintd`, `libpam-fprintd`, `intel-media-va-driver`. Nothing is downloaded.
It installs `/etc/tlp.d/20-lenovo-yoga-c940-14iil.conf` (governors, platform profile `low-power` on battery and
`performance` on AC, both NVMe drives), `/etc/dconf/db/local.d/50-lenovo-yoga-c940-14iil` (GNOME touchpad defaults: tapping off,
disable-while-typing on; see Touchpad) and `/usr/lib/lenovo-yoga-c940-14iil-support/check-features` (read-only feature check).

A Windows virtual machine for this laptop is a separate binary package from this source directory,
`lenovo-yoga-c940-14iil-windows-vm` (see `windows-vm/README.md`); it is not part of this package.

## Features, verified 2026-10-31 on one machine (kernel 6.12.113, GNOME, 15 GiB RAM)

Status: **verified** = evidence captured; **detected** = device and driver present, a human must try it; **not working**.

| Feature | Status | Evidence / notes |
| --- | --- | --- |
| Camera (Bison 5986:2115, UVC) | verified | `ffmpeg -f v4l2 ... /dev/video0` gave a 1280x720 frame of a real scene (mean luma 126, viewed). `uvcvideo`, PipeWire lists it. Needs no extra package. The `camera_power` switch of ideapad-laptop reads 0 either way and does not reflect the shutter. The camera shutter switch electronically cuts the sensor: with it closed the camera enumerates and starts streaming but delivers zero frames; slide it to the other position (which position is closed differs between units). `check-features` captures frames to tell the two apart. The `camera-shutter-watch` service (enabled by the package, root) reads the uvcvideo debugfs stream statistics without opening the camera and, when a stream runs for 3 s with no new frame, sends the active graphical user one desktop notification; closing the shutter with the camera idle warns about nothing. |
| Fingerprint (Synaptics 06cb:00be) | **not working** | Not supported by libfprint 1.94.9 (Debian 13) nor by upstream master (1.94.100, 2026-09-02); adding the id to the synaptics driver was tried and fails. Details in section Fingerprint below. |
| Wi-Fi AX201 | verified | `iwlwifi` loaded firmware 77 (`Qu-c0-hr-b0-77.ucode`), associated to the home AP. `iwl-debug-yoyo.bin` "failed to load" lines are optional-file noise. |
| Bluetooth AX201 | verified | `ibt-19-32-4.sfi` loaded, `bluetoothctl list` shows the controller. Pairing a device not tried. |
| Audio device, SOF + ALC298 | verified | `sof-hda-dsp` card; UCM `sof-hda-dsp` present; PipeWire sinks Speaker, 3x HDMI/DP, source Stereo Microphone. Codec subsystem 17aa:3818 matches the kernel's "Lenovo C940" quirk. |
| Speakers | verified | A 1 kHz sine from `speaker-test -D hw:0,0` (2 s, mixer Speaker 63%, unchanged) was recorded by the microphone array: 1 kHz band -23 dB versus -63 dB without tone. Whether the bass speakers are audible is a human check. |
| Microphone array (2 DMIC) | verified | `arecord -D hw:0,6` records; mean -39 dB (room) and tone -23 dB as above. |
| Headphone jack, HDMI/DP audio | detected | Mixer and PipeWire nodes exist; nothing plugged in. |
| Screen brightness | verified | `intel_backlight` (max 496): wrote 200, read back 200, restored. |
| Keyboard backlight | verified | `platform::kbd_backlight` (levels 0..1): wrote 1, read back 1, restored. |
| Accelerometer / auto-rotate | detected | ISH sensor hub, `accel_3d`; `iio-sensor-proxy` reports `AccelerometerOrientation normal`. Whether the screen rotates correctly in tablet mode needs a human. No hwdb mount-matrix entry exists for this model; if the rotation is wrong, add one. |
| Tablet-mode switch | detected | `Lenovo Yoga Tablet Mode Control switch` input device; events not triggered. |
| Touchscreen, pen | detected | `Wacom HID 51E3 Finger` and `Pen` devices (`wacom`, `hid_multitouch`, libwacom 2.14). |
| Touchpad | verified | `SYNA2B31:00 06CB:CD3E Touchpad` (I2C HID, clickpad, no pressure or touch-size axes). Disable-while-typing works: libinput tags the i8042 keyboard internal and the I2C touchpad internal and logs `dwt activated with ... Touchpad<->AT Translated Set 2 keyboard`; GNOME's `disable-while-typing` is true. But libinput ignores the pad for only 0.2 s after a single key, 0.5 s during continuous typing, and not at all after Ctrl/Alt shortcuts, and GNOME 48 defaults `tap-to-click` to true, so a thumb brushing the pad a moment after typing clicked (moving the caret), and three brushes made a triple click that selected the whole field. This package therefore sets GNOME defaults tap-to-click off, disable-while-typing on (`/etc/dconf/db/local.d/50-lenovo-yoga-c940-14iil`); a user who turns tapping back on in Settings gets the stray clicks back. Evidence (2026-12-01, yoga1) in section Touchpad below. The `... Mouse` node (event4) is the HID mouse collection; it sent no events while idle and in touchpad mode it is normally silent. |
| Thunderbolt 3 / USB-C | detected | `thunderbolt` bound, `bolt` recommended. One harmless `uid crc8 mismatch` at boot. Nothing plugged in. |
| HDMI | detected | 3 DP connectors, 0 HDMI cable tested. |
| Hot keys, Fn lock | detected | `Ideapad extra buttons`, `fn_lock` attribute. |
| Power / platform profile | verified | ideapad `platform_profile` readable (low-power, balanced, performance), so TLP sets it. |
| Battery charge limit | verified | Conservation mode (ideapad-laptop `conservation_mode`) is on by default through TLP (`STOP_CHARGE_THRESH_BAT0=1` in this package's TLP file); the firmware holds the charge at about 55-60%. There is no 80% or other percentage setting on this model (no `charge_control_*_threshold`). A write takes effect after about 3 s, so an immediate read-back shows the old value (checked 2026-11-25 on two machines, BIOS AUCN59WW). Off until the next boot (full charge or calibration): `sudo tlp setcharge 0 0 BAT1`; the battery is BAT1, and naming BAT0 fails with "battery BAT0 not present". TLP applies the setting again at every boot, so a reboot turns it back on (checked on yoga2), or at once: `sudo tlp setcharge 0 1 BAT1`. |
| Suspend / hibernate | detected, not tried | `mem_sleep` default `s2idle`, `deep` listed; not suspended (remote machine). |
| SD reader, privacy shutter | not present | This model has neither. |

Batteries (2026-11-25, yoga1 and yoga2): both machines have aftermarket packs whose gauges report generic values
(manufacturer "Simplo", model "BASE-BAT", serials "25"/"1F", cycle_count 0) and a full capacity above design
(64.3 and 65.6 Wh against 60 Wh). The percentage the firmware uses for conservation mode comes from that gauge, so the real
stop level may differ from 55-60% until the gauge has learned the cells. One calibration cycle (`sudo tlp setcharge 0 0 BAT1`, charge
full, run down to the system's low-battery shutdown, recharge to full at once, then reboot to turn conservation back on) lets it learn. The earlier
machine (bruce-yoga) reported 6.9 Wh against 60 Wh, the same kind of untrained gauge.

## Touchpad

Tested 2026-12-01 on yoga1 (libinput 1.28.1, GNOME 48.7, kernel 6.12.117), without touching Bruce's session: the touchpad and
keyboard were cloned with `evemu-device` (same names, bus and axes) and a udev rule in `/run/udev/rules.d` put the clones on a
separate seat (`ID_SEAT=seat_dwttest`), which GNOME (seat0) does not read; `libinput debug-events --udev seat_dwttest`
watched them while a script wrote keys and taps. With tapping on (GNOME's default):

| Case | Result |
| --- | --- |
| Tap, no typing | click |
| Typing (6 keys, 0.12 s apart), tap 0.12 s or 0.4 s after the last key | suppressed (`palm detected (typing)`) |
| Touch begins between keys | suppressed |
| Typing, tap 0.7 s or 1.0 s after the last key | click |
| Typing, triple tap 0.7 s after | three clicks (triple click: selects the field) |
| One key, tap 0.3 s after | click |
| Ctrl+key six times, tap 0.12 s after | click (shortcuts do not trigger disable-while-typing) |

The same script with tapping off: no button event in any case. libinput has no quirk for the typing timeout, and the pairing
needs none (`libinput quirks list` shows only `AttrKeyboardIntegration=internal` on the keyboard and nothing for the touchpad), so
the fix is the GNOME default, not a quirk or a service. The dconf default reaches a running GNOME session only after a log out and
in, because GNOME reads `/etc/dconf/profile/user` (created by this package when missing) when the session starts.

## Fingerprint

Evidence, 2026-10-31, on this machine (all tested through libfprint's own probe, no raw USB writes, nothing flashed or installed
system-wide):

- Upstream libfprint master (commit 6f9479c, 2026-09-02, "1.94.100") lists 06cb:00be only in the "known unsupported devices"
  hwdb list; the synaptics driver table has 00BD, 00C2 ... but not 00BE. Debian 13 has libfprint 1.94.9 and fprintd 1.94.5, also
  without it. Six upstream issues ask for 00be (#296, #328, #609, #664, #757, #812), all closed without a driver.
- fwupd (`fwupdmgr get-devices`) lists no fingerprint device here, so the `synaptics_prometheus` plugin does not claim 00be and no firmware update
  exists on LVFS for it. Nothing was flashed.
- Experiment: master built with only `{ .pid = 0x00BE }` added to `drivers/synaptics/synaptics.c` (scratch build under `~/fp`,
  not installed). The sensor answers the first command (firmware: version 10.1, build 3031663, build time 2019-08-14, product 65),
  then the driver's next command gets "Corrupted message received", and probe ends with "unsupported firmware version"; no device
  is created. This matches upstream issue #812 byte for byte. So 00be speaks a different message format from the Prometheus
  parts the driver handles (possibly the older "Tudor" family that only the third-party synaTudor, built from the
  Windows driver, drives; not verified). Stopped there, as agreed: no further guessing at the protocol.
- Same family on the HP Spectre x360 16 (06cb:00ff) is also on the unsupported list; the same one-line change is not expected
  to work there.

What would be needed: a clean-room driver for the Tudor/Metallica protocol (needs USB captures from Windows), or Synaptics
publishing it. Follow-up: `night_shift_todo/low/yoga-c940-fingerprint-00be-needs-new-driver-*.md` in hams_com.
Revert note: the experiment installed no packages; only build tools (`apt-get build-dep libfprint-2-2`, git) were added to the machine.

## Checklist for Bruce (needs a human)

1. Fingerprint: not supported, nothing to enroll (see Fingerprint). If a future libfprint supports it: `fprintd-enroll`, then GNOME Settings, Users.
2. Rotate the lid to tablet position: `sudo libinput debug-events` (package `libinput-tools`) shows `SWITCH_TOGGLE tablet-mode`;
   the screen should rotate when the machine is turned and the on-screen keyboard appear.
3. Touch the screen and draw with the pen: `sudo libinput debug-events` shows `TOUCH_DOWN` and `TABLET_TOOL_*`.
4. Listen to both speaker pairs: `speaker-test -D hw:0,0 -c2 -t wav -l 1`; plug in headphones and an HDMI monitor.
5. Fn keys: brightness, volume, mic mute, keyboard backlight, airplane mode.
6. Suspend (`systemctl suspend`) with the lid and power button, check wake, Wi-Fi and camera afterwards.
7. `sudo apt install ./grub-large-console_*.deb` (not yet installed on this machine), reboot once and look at the GRUB menu.

Installing `convertible-power` replaced `power-profiles-daemon` with TLP on this machine (`check-features` printed OK for every
device line; fingerprint WARN as above).

Run `sudo /usr/lib/lenovo-yoga-c940-14iil-support/check-features` any time.

Licence: GPL-3.0-or-later.

## Keyboard state dump: `yoga-keyboard-state`

For the 2026-12-04 bug (after a lid-close resume every key typed with inverted case; logging out fixed it), run
`yoga-keyboard-state` as the desktop user while it is happening and keep the output. It prints evdev keys held and LEDs, the LED
GNOME drives from mutter's seat state, Xwayland's state (`xset q`) and what a Wayland client is told (a small GTK window that
needs keyboard focus), and says MISMATCH if the Caps Lock lines differ. On GNOME 48 `org.gnome.Shell.Eval` is refused unless unsafe
mode is on, so the shell cannot be asked directly; the LED stands in for mutter's backend state.

## Lid closed on AC power (2026-12-04)

yoga1 suspended (s2idle) with the lid closed while on AC, cutting off a remote session. Cause: every suspend in the journal is
`systemd-logind: Lid closed. Suspending...`; logind.conf is empty so `HandleLidSwitchExternalPower` defaults to `suspend`. GNOME is
not involved: `sleep-inactive-ac-type` is already `nothing` and no logind idle action is set. The package installs
`/etc/systemd/logind.conf.d/50-lenovo-yoga-c940-14iil.conf` with `HandleLidSwitchExternalPower=ignore` (and `HandleLidSwitchDocked=ignore`,
already logind's default) and signals logind to reread it; on battery the lid still suspends. No log out needed.

## Caps Lock inverted after resume: cause and workaround (2026-12-04, yoga1)

After a lid-close s2idle resume on yoga1 (Debian 13, GNOME 48.7 on Wayland) every app typed capitals without Shift and lowercase
with it. The Caps Lock LED was on; pressing Caps Lock turned it off and the inversion stayed. Kernel evdev was clean (no key held,
plain KEY_A events); changing `xkb-options` (a keymap reload), Shift taps and `ibus restart` did nothing; logging out and in fixed
it. So the state is inside the compositor, not the keyboard or the kernel.

What the mutter 48.7 and gnome-shell 48.7 source shows (read, not yet reproduced):

- mutter keeps two xkb states. The backend one (`meta-seat-impl.c`) drives the LED; the Wayland one (`meta-wayland-keyboard.c`)
  produces the modifiers sent to every Wayland client, and to Xwayland, hence to X clients. Both are rebuilt on a keymap change with
  their locked/latched modifiers carried over, which is why the keymap reload and Shift taps changed nothing.
- In a focused text field `meta_display_handle_event` first offers each key event to the input method; if it is "filtered" the
  event is not shown to the Wayland keyboard state until the shell puts a copy back. gnome-shell sends every key to IBus
  (GNOME Shell's inputMethod.js, `vfunc_filter_key_event`) and puts the copy back only when IBus answers; an error or a cancelled request
  (`catch` only logs) drops the event for good. The LED toggled (backend), the Wayland state did not: "LED off, clients inverted".
- Not shown: what made the first reply go missing around the resume. No kernel i8042/atkbd message, no mutter or IBus error and no
  logind pause appear in the journal around 12:52 (s2idle does not pause the session's devices, so mutter's release/reclaim path is
  not involved); the Ideapad extra-buttons device and an i8042 scancode replay are not supported by any evidence.

`gnome-shell/yoga-lock-key-bypass@hams.com` (installed to `/usr/share/gnome-shell/extensions/`, enabled by the dconf default
`enabled-extensions`, active from the next login) makes IBus's `process_key_event_async` answer Caps, Num, Scroll and Shift Lock
at once with "not handled", so those events never wait on IBus. Plain IBus engines do not use those keys. It is a workaround for the
suspected cause and has not been tested on a resume: if the bug returns, run `yoga-keyboard-state` while it is present.
