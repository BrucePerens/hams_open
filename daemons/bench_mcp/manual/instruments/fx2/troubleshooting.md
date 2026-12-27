---
title: FX2 bench troubleshooting
summary: Symptoms, causes and next actions, in escalation order.
see_also: [concepts/errors]
instrument: fx2
verified: fixtures only
---

# FX2 bench troubleshooting

| Symptom | Likely cause | Do |
|---|---|---|
| no USB device with that id | cable, image not loaded, wrong `usb_id` | check the cable and `lsusb`; load the bench image |
| permission denied | no udev rule for the user | add a rule for the id, replug |
| station I/O image refused | the relay's image is loaded | load the bench image; never use the relay's board here |
| a request STALLs | the board refused an argument or an order | read the error; call `bench_fx2_safe_state`, then `bench_fx2_info` |
| link error after retries | cable or hub | `bench_usb_reset`, then power-cycle the hub port the owner marked, else replug |
| SAFE STATE NOT CONFIRMED | an output may still be driven | unplug the board's USB cable now and tell the owner |
| I2C no acknowledge | wiring, pull-ups, address | `bench_fx2_i2c_scan` |
