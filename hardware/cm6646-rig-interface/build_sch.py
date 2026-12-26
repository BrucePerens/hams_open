#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Generate cm6646_rig_interface.kicad_sch (KiCad 9) from rig_design.py.

One flat sheet: every part is a standard KiCad library symbol (embedded) placed on a grid, and every pin
carries a net label, so connectivity is by name (what rig_design.py says is what the board gets).
The CM6646 symbol is generated here from the datasheet pin table.  ERC: `kicad-cli sch erc`.
"""
import os
import re
import uuid

import rig_design as D
import sym_extract as S

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = str(uuid.uuid5(uuid.NAMESPACE_URL, "hams_open/cm6646-rig-interface"))
_n = [0]


def uid():
    _n[0] += 1
    return str(uuid.uuid5(uuid.NAMESPACE_URL, "cm6646/%d" % _n[0]))


def cm6646_symbol():
    """Generated 49-pin symbol: pins 1-24 left, 25-49 right (EP last), all passive."""
    pins = []
    left = [(n, D.CM_PINS[n][0]) for n in range(1, 25)]
    right = [(n, D.CM_PINS[n][0]) for n in range(25, 50)]
    h = 25 * 2.54
    out = ['\t(symbol "CM6646"\n\t\t(exclude_from_sim no)\n\t\t(in_bom yes)\n\t\t(on_board yes)\n'
           '\t\t(property "Reference" "U" (at 0 %.2f 0) (effects (font (size 1.27 1.27))))\n'
           '\t\t(property "Value" "CM6646" (at 0 %.2f 0) (effects (font (size 1.27 1.27))))\n'
           '\t\t(property "Footprint" "" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))\n'
           '\t\t(property "Datasheet" "https://www.cmedia.com.tw" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))\n'
           '\t\t(property "Description" "C-Media CM6646 USB 2.0 HS audio codec, QFN-48" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))\n'
           % (h / 2 + 2.54, -h / 2 - 2.54),
           '\t\t(symbol "CM6646_0_1"\n\t\t\t(rectangle (start -12.7 %.2f) (end 12.7 %.2f) (stroke (width 0.254) (type default)) (fill (type background)))\n\t\t)\n' % (h / 2, -h / 2),
           '\t\t(symbol "CM6646_1_1"\n']
    for i, (n, name) in enumerate(left):
        y = h / 2 - 1.27 - i * 2.54
        out.append('\t\t\t(pin passive line (at -17.78 %.2f 0) (length 5.08) (name "%s" (effects (font (size 1.0 1.0)))) (number "%d" (effects (font (size 1.0 1.0)))))\n' % (y, name, n))
    for i, (n, name) in enumerate(right):
        y = h / 2 - 1.27 - i * 2.54
        out.append('\t\t\t(pin passive line (at 17.78 %.2f 180) (length 5.08) (name "%s" (effects (font (size 1.0 1.0)))) (number "%d" (effects (font (size 1.0 1.0)))))\n' % (y, name, n))
    out.append('\t\t)\n\t)\n')
    return "".join(out)


def lib_symbol(sym):
    """Return (lib_id, symbol text renamed to lib:name, pins) for 'Lib:Name[:Value override]'."""
    parts = sym.split(":")
    lib, name = parts[0], parts[1]
    if lib == "hams":
        txt = cm6646_symbol()
        pins = S.pins(txt)
        return "hams:CM6646", txt.replace('(symbol "CM6646"', '(symbol "hams:CM6646"', 1), pins
    txt = S.extract(lib, name)
    pins = S.pins(txt)
    txt = txt.replace('(symbol "%s"' % name, '(symbol "%s:%s"' % (lib, name), 1)
    return "%s:%s" % (lib, name), txt, pins


def label(net, x, y, pin_ang):
    ang = {0: 180, 180: 0, 90: 270, 270: 90}[pin_ang]
    just = "right" if ang == 180 else ("left" if ang == 0 else "left")
    return ('\t(label "%s"\n\t\t(at %.2f %.2f %d)\n\t\t(effects (font (size 1.27 1.27)) (justify %s bottom))\n\t\t(uuid "%s")\n\t)\n'
            % (net, x, y, ang, just, uid()))


def main():
    libs, body = {}, []
    cols, colw, rowh = 8, 85.0, 0.0
    x0, y0 = 40.0, 40.0
    cx, cy, rowmax = x0, y0, 0.0
    # sort: big parts first so the grid stays tidy
    parts = sorted(D.PARTS, key=lambda p: -len(p["pins"]))
    i = 0
    for p in parts:
        lid, txt, pins = lib_symbol(p["sym"])
        libs.setdefault(lid, txt)
        ys = [q["y"] for q in pins]; xs = [q["x"] for q in pins]
        w = (max(xs) - min(xs)) + 50.0
        h = (max(ys) - min(ys)) + 12.0
        if cx + w > x0 + colw * cols:
            cx, cy, rowmax = x0, cy + rowmax + 10.0, 0.0
        px, py = cx - min(xs) + 25.0, cy - min(ys) + 6.0 + 0   # symbol origin
        py = cy + max(ys) + 6.0
        px, py = round(px / 2.54) * 2.54, round(py / 2.54) * 2.54
        cx += w
        rowmax = max(rowmax, h)
        props = [("Reference", p["ref"], px, py - max(ys) - 3.0), ("Value", p["value"], px, py - min(ys) + 3.0),
                 ("Footprint", p["fp"], px, py), ("Datasheet", "", px, py), ("Description", p["desc"], px, py)]
        t = ['\t(symbol\n\t\t(lib_id "%s")\n\t\t(at %.2f %.2f 0)\n\t\t(unit 1)\n\t\t(exclude_from_sim no)\n\t\t(in_bom yes)\n\t\t(on_board yes)\n\t\t(dnp %s)\n\t\t(uuid "%s")\n'
             % (lid, px, py, "yes" if p["dnp"] else "no", uid())]
        for k, v, tx, ty in props:
            hide = " hide" if k in ("Footprint", "Datasheet", "Description") else ""
            t.append('\t\t(property "%s" "%s" (at %.2f %.2f 0) (effects (font (size 1.27 1.27))%s))\n' % (k, v.replace('"', "'"), tx, ty, hide))
        for q in pins:
            t.append('\t\t(pin "%s" (uuid "%s"))\n' % (q["num"], uid()))
        t.append('\t\t(instances (project "cm6646_rig_interface" (path "/%s" (reference "%s") (unit 1))))\n\t)\n' % (ROOT, p["ref"]))
        body.append("".join(t))
        for q in pins:
            net = p["pins"].get(q["num"], "")
            sx, sy = px + q["x"], py - q["y"]
            if net:
                body.append(label(net, sx, sy, q["ang"]))
            elif q["num"] in p["pins"] or p["sym"].startswith(("hams:", "Connector_Audio")):
                body.append('\t(no_connect (at %.2f %.2f) (uuid "%s"))\n' % (sx, sy, uid()))
    out = ['(kicad_sch\n\t(version 20250114)\n\t(generator "build_sch.py")\n\t(generator_version "9.0")\n\t(uuid "%s")\n\t(paper "A0")\n' % ROOT,
           '\t(title_block (title "CM6646 generalized rig interface") (rev "A")'
           ' (comment 1 "SPDX-License-Identifier: AGPL-3.0-or-later") (comment 2 "Generated by build_sch.py from rig_design.py"))\n',
           "\t(lib_symbols\n"]
    for t in libs.values():
        out.append("".join("\t" + ln + "\n" for ln in t.rstrip("\n").split("\n")))
    out.append("\t)\n")
    out.extend(body)
    out.append('\t(sheet_instances (path "/" (page "1")))\n\t(embedded_fonts no)\n)\n')
    path = os.path.join(HERE, "cm6646_rig_interface.kicad_sch")
    open(path, "w").write("".join(out))
    print("wrote", path, len(D.PARTS), "symbols")


if __name__ == "__main__":
    main()
