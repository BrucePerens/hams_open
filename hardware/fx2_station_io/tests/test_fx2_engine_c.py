# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Bruce Perens and the hams.com contributors.
"""The firmware's C engine, compiled for the host, against the software model the other tests run on.

Random map, key, heartbeat, time and USB events go to both; their status records must stay equal. USB
reset and suspend are the engine call station_io.c makes (io_release_all), with no 8051 involved.
"""
import ctypes
import os
import random  # audit-ignore-weak-random: seeded, so a failing sequence can be replayed
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(ROOT, "tools"))

from fx2_simulator import SimulatedStationEngine  # noqa: E402
from hams_fx2 import REL_USB_RESET, REL_USB_SUSPEND, STATUS_LEN  # noqa: E402

STUBS = {
    "fx2_regs.h": "#include <stdint.h>\ntypedef uint8_t u8; typedef uint16_t u16; typedef uint32_t u32;\n"
                  "#define __xdata\n#define __code\nextern u8 IOA, OEA;\n",
    "fx2_timer.h": "u32 timer_ms(void); void timer_stamp(u32 *ms, u16 *sub); u16 timer_loop_max(void);\n",
    "glue.c": '#include "io_engine.h"\n#include "fx2_timer.h"\nu8 IOA, OEA; static u32 now;\n'
              "u32 timer_ms(void) { return now; }\n"
              "void timer_stamp(u32 *m, u16 *s) { *m = now; *s = 0; }\n"
              "u16 timer_loop_max(void) { return 0x120; }\n"
              "const u8 board_chan_pin[IO_NCH] = { 0, 1 };\n"
              "u8 board_pin_channel(u8 p) { return p < IO_NCH ? p : IO_NO_CHAN; }\n"
              "void step(int n) { while (n--) { now++; io_tick(); } }\n"
              "void restart(void) { io_map_begin(); now = 0; io_init(); }\n",
}


# Tests [@ANCHOR: hardware_fx2_simulator_simulated_station_engine]
@unittest.skipUnless(shutil.which("gcc"), "gcc not installed")
class EngineMatchesModelTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        # io_engine.c includes its headers from its own directory, so it is copied next to the stubs.
        for name in ("io_engine.c", "io_engine.h"):
            shutil.copy(os.path.join(ROOT, "core", name), cls.tmp.name)
        for name, text in STUBS.items():
            with open(os.path.join(cls.tmp.name, name), "w", encoding="ascii") as f:
                f.write(text)
        so = os.path.join(cls.tmp.name, "engine.so")
        subprocess.run(["gcc", "-shared", "-fPIC", "-o", so, "io_engine.c", "glue.c"],
                       cwd=cls.tmp.name, check=True)
        cls.lib = ctypes.CDLL(so)

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def status(self):
        buf = ctypes.create_string_buffer(STATUS_LEN)
        self.lib.io_fill_status(buf)
        return buf.raw

    def run_sequence(self, seed):
        lib, sim, rng, seq = self.lib, SimulatedStationEngine(), random.Random(seed), 0
        lib.restart()
        history = []
        for _ in range(80):
            op = rng.choices(["map_begin", "map_pin", "map_param", "map_heartbeat", "map_commit", "key",
                              "heartbeat", "step", "bus_reset", "suspend"],
                             [2, 8, 8, 1, 5, 14, 14, 14, 1, 1])[0]
            args = ()
            if op == "map_pin":
                args = (rng.choice([0, 1, 1, 0, 3]), rng.choice([0, 1, 2, 3, 1, 2, 4]),
                        rng.choice([8, 9, 10, 12, 13, 14, 0, 11]))
            elif op == "map_param":
                args = (rng.choice([0, 1, 3]), rng.choice([1, 2, 3, 4, 5, 5, 6]), rng.choice([0, 1, 5, 20, 100]))
            elif op == "map_heartbeat":
                args = (rng.choice([0, 30, 200]),)
            elif op == "key":
                args = (rng.choice([0, 1, 3]), rng.choice([0, 1, 1]))
            elif op == "heartbeat":
                seq += rng.random() > 0.1
                args = (seq, rng.choice([sim.keyed_mask()] * 6 + [0, 1, 2, 3]))
            elif op == "step":
                args = (rng.choice([1, 3, 10, 50, 500, 3000]),)
            if op in ("bus_reset", "suspend"):
                lib.io_release_all(REL_USB_RESET if op == "bus_reset" else REL_USB_SUSPEND)
                getattr(sim, op)()
            else:
                getattr(lib, op if op == "step" else "io_" + op)(*args)
                getattr(sim, op)(*args)
            history.append((op, args))
            self.assertEqual(list(self.status()), list(sim.status()), f"seed {seed}: {history}")

    def test_random_sequences_leave_the_engine_and_the_model_in_the_same_state(self):
        for seed in range(2000):
            self.run_sequence(seed)


if __name__ == "__main__":
    unittest.main()
