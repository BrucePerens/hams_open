#!/usr/bin/env python3
"""Regenerate tests/msk144_data/oracle_golden_msk40.txt from the oracle: gen_golden40.py <msk40_frames> > file.
Each line: message|ichk|message sent|12-bit hash|40 channel tones. ichk 0 hashes the call pair;
10000+n sends the 16-bit message n directly."""
import subprocess, sys
PAIRS = ["K1ABC W9XYZ", "W9XYZ K1ABC", "G4ABC PA9XYZ", "JA1ABC VK2XYZ", "N0CALL AB1CD"]
RPT = ["-03", "+00", "+03", "+06", "+10", "+13", "+16", "R-03", "R+00", "R+03", "R+06", "R+10", "R+13", "R+16", "RRR", "73"]
def run(msg, ichk):
    r = subprocess.run([sys.argv[1], msg] + ([str(ichk)] if ichk else []), capture_output=True, text=True).stdout.split("\n")
    print(f"{msg}|{ichk}|{r[0]}|{r[1]}|{r[2]}")
for p in PAIRS:
    for r in RPT:
        run(f"<{p}> {r}", 0)
for n in (0, 1, 0x8000, 0xFFFF, 0x1234, 0xA5A5, 0x00F0, 0x7FFE):
    run("<K1ABC W9XYZ> +00", 10000 + n)
