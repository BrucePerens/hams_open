#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. All Rights Reserved.
"""Every hardware design document starts with the AGPL-3.0 hardware preface (Bruce, 2026-12-09, item 20), and no file
under hardware/ names CERN-OHL-S-2.0 as the licence. Design documents: the README and PROTOCOL files of the board
directories (fx2_*, rig_interface*), USB_DEVICE_TYPES.md, and any README under a directory with a schematic or layout.
Run: python3 -m unittest hardware/test_hardware_licence_preface.py
"""
import pathlib
import unittest

HERE = pathlib.Path(__file__).resolve().parent
PREFACE = (
    "This license applies only to the documentation herein. Since 17 USC 102(b) limits the scope of copyright, "
    "and schematics can not be copyrighted, this license does not limit in any way the construction of an actual "
    "hardware device."
)
BOARD_DIRS = ("fx2_station_io", "fx2_bench", "rig_interface", "site_power_controller")


def design_docs():
    docs = [HERE / "USB_DEVICE_TYPES.md"]
    for d in HERE.iterdir():
        if d.is_dir() and d.name.startswith(BOARD_DIRS):
            docs += [p for p in d.rglob("*.md") if "upstream" not in p.parts]
    docs += [p for p in HERE.rglob("*.md") if p.parent != HERE and any(
        q.suffix in (".kicad_sch", ".kicad_pcb", ".sch") for q in p.parent.iterdir())]
    return sorted(set(docs))


class HardwarePreface(unittest.TestCase):
    def test_design_docs_exist(self):
        names = {p.name for p in design_docs()}
        self.assertIn("PROTOCOL.md", names)
        self.assertIn("USB_DEVICE_TYPES.md", names)

    def test_every_design_doc_carries_the_preface_first(self):
        for p in design_docs():
            lines = [ln for ln in p.read_text().splitlines()]
            # the preface is the first non-title paragraph: within the first 5 lines
            head = " ".join(lines[:6])
            self.assertIn(PREFACE, head, f"{p.relative_to(HERE)} lacks the hardware preface at the top")

    def test_no_cern_licence_named(self):
        for p in HERE.rglob("*"):
            if p.is_file() and p.suffix in (".md", ".c", ".h", ".py", ".txt", "") and p.name != pathlib.Path(__file__).name:
                try:
                    text = p.read_text()
                except (UnicodeDecodeError, OSError):
                    continue
                if "upstream" in p.parts:
                    continue
                self.assertNotIn("CERN-OHL-S-2.0", text, str(p.relative_to(HERE)))

    def test_each_board_dir_states_agpl(self):
        for d in HERE.iterdir():
            if d.is_dir() and d.name.startswith(BOARD_DIRS):
                texts = " ".join(p.read_text() for p in d.glob("*") if p.is_file() and p.suffix in ("", ".md"))
                self.assertIn("AGPL-3.0", texts, d.name)


if __name__ == "__main__":
    unittest.main()
