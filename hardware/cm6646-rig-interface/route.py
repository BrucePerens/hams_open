#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Autoroute the generated board with Freerouting (headless) via Specctra DSN/SES.

    python3 route.py IN.kicad_pcb OUT.kicad_pcb --freerouting /path/to/freerouting [--passes N]

Needs a Freerouting >= 2.x launcher (https://github.com/freerouting/freerouting, GPL-3).  It is a build-time
tool only: nothing of it ships in this repository.  The hand-routed USB pair and the planes are exported
as fixed wires/planes and are not touched.
"""
import argparse
import os
import subprocess
import tempfile

import pcbnew

ap = argparse.ArgumentParser()
ap.add_argument("inp"); ap.add_argument("out")
ap.add_argument("--freerouting", required=True)
ap.add_argument("--passes", type=int, default=40)
a = ap.parse_args()

board = pcbnew.LoadBoard(a.inp)
with tempfile.TemporaryDirectory() as td:
    dsn, ses = os.path.join(td, "b.dsn"), os.path.join(td, "b.ses")
    assert pcbnew.ExportSpecctraDSN(board, dsn), "DSN export failed"
    # keep signals off the two inner layers: they are the ground and power planes (appnote: solid GND plane)
    txt = open(dsn).read()
    for lay in ("In1.Cu", "In2.Cu"):
        txt = txt.replace("(layer %s\n      (type signal)" % lay, "(layer %s\n      (type power)" % lay)
    open(dsn, "w").write(txt)
    subprocess.run([a.freerouting, "-de", dsn, "-do", ses, "-mp", str(a.passes), "-mt", "8"], check=True)
    assert pcbnew.ImportSpecctraSES(board, ses), "SES import failed"
    pcbnew.ZONE_FILLER(board).Fill(board.Zones())
    pcbnew.SaveBoard(a.out, board)
    import build_pcb
    build_pcb.relabel(board)
    pcbnew.SaveBoard(a.out, board)
print("routed ->", a.out)
