#!/usr/bin/env python3
"""Regenerate tests/msk144_data/oracle_golden40.txt from the oracle: gen_golden40.py <msk40_frames> > file.
Each line: message|message sent|16 message bits (first bit first)|32 codeword bits|40 channel tones|12-bit hash."""
import subprocess, sys
CALLS = [("K1ABC", "W9XYZ"), ("G4ABC", "PA9XYZ"), ("PJ4/K1ABC", "W9XYZ"), ("JA1ABC", "VK2XYZ/P"), ("W1AW", "N0CALL")]
RPTS = ["-03", "+00", "+03", "+06", "+10", "+13", "+16", "R-03", "R+00", "R+03", "R+06", "R+10", "R+13", "R+16",
        "RRR", "73"]
for a, b in CALLS:
    for r in RPTS:
        m = f"<{a} {b}> {r}"
        o = subprocess.run([sys.argv[1], m], capture_output=True, text=True).stdout.split("\n")
        print(f"{m}|{o[0]}|{o[1]}|{o[2]}|{o[3]}|{o[4]}")
