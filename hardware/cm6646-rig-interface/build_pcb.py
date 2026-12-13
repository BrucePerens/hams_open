#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Generate cm6646_rig_interface.kicad_pcb from rig_design.py with the pcbnew Python API.

Run with KiCad's python (apt kicad: plain /usr/bin/python3 has `pcbnew`):
    python3 build_pcb.py [--out cm6646_rig_interface.kicad_pcb]

Steps: 4-layer stackup + rules, outline + mounting holes, place footprints, assign nets, hand-route the
USB 2.0 pair, add the AGND/DGND split ground plane (In1) and the power plane (In2), silkscreen the
kludge-area labels.  Routing of the remaining nets is done by route.py (Freerouting) afterwards.
"""
import math
import os
import sys

import pcbnew

import rig_design as D

HERE = os.path.dirname(os.path.abspath(__file__))
FPDIR = os.environ.get("KICAD9_FOOTPRINT_DIR", "/usr/share/kicad/footprints")
MM = pcbnew.FromMM
V = lambda x, y: pcbnew.VECTOR2I(MM(x), MM(y))


def custom_cm6646_footprint():
    """QFN-48 5x5 mm, pitch 0.35, 10-14-10-14 pin split, EP 3.7x3.7 (datasheet E02-0072 v2.20 sec. 9).

    Pin 1 at the top-left corner; counter-clockwise: left 1-10, bottom 11-24, right 25-34, top 35-48.
    """
    fp = pcbnew.FOOTPRINT(None)
    fp.SetFPID(pcbnew.LIB_ID("hams", "QFN-48-1EP_5x5mm_P0.35mm_10-14-10-14_EP3.7x3.7mm"))
    fp.SetReference("U1")
    fp.SetValue("CM6646")
    pitch, half = 0.35, 2.5

    def pad(num, x, y, w, h, shape=pcbnew.PAD_SHAPE_ROUNDRECT):
        p = pcbnew.PAD(fp)
        p.SetNumber(str(num))
        p.SetAttribute(pcbnew.PAD_ATTRIB_SMD)
        p.SetShape(shape)
        p.SetSize(V(w, h))
        p.SetPosition(V(x, y))
        p.SetLayerSet(pcbnew.PAD.SMDMask())
        if shape == pcbnew.PAD_SHAPE_ROUNDRECT:
            p.SetRoundRectRadiusRatio(0.25)
        fp.Add(p)
        return p

    def span(n):
        return [(-(n - 1) / 2 + i) * pitch for i in range(n)]

    for i, y in enumerate(span(10)):                 # left, top to bottom
        pad(1 + i, -half, y, 0.8, 0.2)
    for i, x in enumerate(span(14)):                 # bottom, left to right
        pad(11 + i, x, half, 0.2, 0.8)
    for i, y in enumerate(reversed(span(10))):       # right, bottom to top
        pad(25 + i, half, y, 0.8, 0.2)
    for i, x in enumerate(reversed(span(14))):       # top, right to left
        pad(35 + i, x, -half, 0.2, 0.8)
    pad(49, 0, 0, 3.7, 3.7, pcbnew.PAD_SHAPE_RECT)
    for gx in (-1.2, 0, 1.2):                        # thermal / ground vias under the exposed pad
        for gy in (-1.2, 0, 1.2):
            p = pcbnew.PAD(fp)
            p.SetNumber("49")
            p.SetAttribute(pcbnew.PAD_ATTRIB_PTH)
            p.SetShape(pcbnew.PAD_SHAPE_CIRCLE)
            p.SetSize(V(0.5, 0.5))
            p.SetDrillSize(V(0.3, 0.3))
            p.SetPosition(V(gx, gy))
            p.SetLayerSet(pcbnew.PAD.PTHMask())
            fp.Add(p)

    def line(x1, y1, x2, y2, layer, w=0.12):
        s = pcbnew.PCB_SHAPE(fp)
        s.SetShape(pcbnew.SHAPE_T_SEGMENT)
        s.SetStart(V(x1, y1)); s.SetEnd(V(x2, y2))
        s.SetLayer(layer); s.SetWidth(MM(w))
        fp.Add(s)

    for (a, b, c, d) in [(-2.5, -2.5, 2.5, -2.5), (2.5, -2.5, 2.5, 2.5), (2.5, 2.5, -2.5, 2.5), (-2.5, 2.5, -2.5, -2.5)]:
        line(a, b, c, d, pcbnew.F_Fab)
    line(-3.4, -3.4, 3.4, -3.4, pcbnew.F_CrtYd, 0.05); line(3.4, -3.4, 3.4, 3.4, pcbnew.F_CrtYd, 0.05)
    line(3.4, 3.4, -3.4, 3.4, pcbnew.F_CrtYd, 0.05); line(-3.4, 3.4, -3.4, -3.4, pcbnew.F_CrtYd, 0.05)
    line(-3.0, -2.9, -2.9, -3.0, pcbnew.F_SilkS)     # pin-1 mark
    line(-3.0, -2.9, -3.0, -2.7, pcbnew.F_SilkS)
    return fp


def load_fp(name):
    if name.startswith("hams:"):
        return custom_cm6646_footprint()
    lib, n = name.split(":")
    return pcbnew.FootprintLoad(os.path.join(FPDIR, lib + ".pretty"), n)


def bbox_mm(fp):
    b = fp.GetBoundingBox(False)
    return (pcbnew.ToMM(b.GetLeft()), pcbnew.ToMM(b.GetTop()), pcbnew.ToMM(b.GetRight()), pcbnew.ToMM(b.GetBottom()))


def setup_board(board):
    board.SetCopperLayerCount(4)
    board.SetLayerName(pcbnew.In1_Cu, "In1.Cu")
    ds = board.GetDesignSettings()
    ds.m_TrackMinWidth = MM(0.075)
    ds.m_MinClearance = MM(0.127)
    ds.m_ViasMinSize = MM(0.4)
    ds.m_MinThroughDrill = MM(0.2)
    ds.m_CopperEdgeClearance = MM(0.3)
    nets = ds.m_NetSettings
    dflt = nets.GetDefaultNetclass()
    dflt.SetClearance(MM(0.127)); dflt.SetTrackWidth(MM(0.15))
    dflt.SetViaDiameter(MM(0.45)); dflt.SetViaDrill(MM(0.2))
    return ds


STACKUP = """\t\t(stackup
\t\t\t(layer "F.SilkS" (type "Top Silk Screen"))
\t\t\t(layer "F.Paste" (type "Top Solder Paste"))
\t\t\t(layer "F.Mask" (type "Top Solder Mask") (thickness 0.01))
\t\t\t(layer "F.Cu" (type "copper") (thickness 0.035))
\t\t\t(layer "dielectric 1" (type "prepreg") (thickness 0.2104) (material "FR4") (epsilon_r 4.4) (loss_tangent 0.02))
\t\t\t(layer "In1.Cu" (type "copper") (thickness 0.0152))
\t\t\t(layer "dielectric 2" (type "core") (thickness 1.065) (material "FR4") (epsilon_r 4.6) (loss_tangent 0.02))
\t\t\t(layer "In2.Cu" (type "copper") (thickness 0.0152))
\t\t\t(layer "dielectric 3" (type "prepreg") (thickness 0.2104) (material "FR4") (epsilon_r 4.4) (loss_tangent 0.02))
\t\t\t(layer "B.Cu" (type "copper") (thickness 0.035))
\t\t\t(layer "B.Mask" (type "Bottom Solder Mask") (thickness 0.01))
\t\t\t(layer "B.Paste" (type "Bottom Solder Paste"))
\t\t\t(layer "B.SilkS" (type "Bottom Silk Screen"))
\t\t\t(copper_finish "ENIG")
\t\t\t(dielectric_constraints no)
\t\t)
"""


def add_stackup(path):
    """pcbnew's Python API cannot edit the stackup; write the (stackup) block into the saved file.
    1.6 mm, outer prepreg H = 0.21 mm so W 0.25 / gap 0.15 mm is ~90 ohm differential (IPC-2141 estimate)."""
    t = open(path).read()
    if "(stackup" in t:
        return
    i = t.index("(setup")
    j = t.index("\n", i) + 1
    open(path, "w").write(t[:j] + STACKUP + t[j:])


def outline(board):
    pts = [(0, 0), (D.BOARD_W, 0), (D.BOARD_W, D.BOARD_H), (0, D.BOARD_H)]
    for i in range(4):
        s = pcbnew.PCB_SHAPE(board)
        s.SetShape(pcbnew.SHAPE_T_SEGMENT)
        s.SetStart(V(*pts[i])); s.SetEnd(V(*pts[(i + 1) % 4]))
        s.SetLayer(pcbnew.Edge_Cuts); s.SetWidth(MM(0.1))
        board.Add(s)


def pad_world(fp, number):
    for p in fp.Pads():
        if p.GetNumber() == str(number):
            return pcbnew.ToMM(p.GetX()), pcbnew.ToMM(p.GetY())
    raise KeyError((fp.GetReference(), number))


def inward(edge_y):
    return (0, 1) if edge_y < D.BOARD_H / 2 else (0, -1)


def place_all(board, fps):
    """Place anchored parts first, then `near` parts into the closest free spot."""
    placed = {"F": [(6.0, 42.6, 35.0, 46.4)], "B": []}   # bboxes; F corridor reserved for the USB pair

    def free(fp, side, margin=0.5):
        l, t, r, b = bbox_mm(fp)
        if l < 0.6 or t < 0.6 or r > D.BOARD_W - 0.6 or b > D.BOARD_H - 0.6:
            return False
        for (pl, pt, pr, pb) in placed[side]:
            if l < pr + margin and r > pl - margin and t < pb + margin and b > pt - margin:
                return False
        return True

    order = [p for p in D.PARTS if p["at"]] + [p for p in D.PARTS if not p["at"]]
    for p in order:
        fp = fps[p["ref"]]
        fp.SetOrientationDegrees(p["rot"])
        if p["at"]:
            fp.SetPosition(V(*p["at"]))
        else:
            ref, pad, dist = p["near"]
            tgt = fps[ref]
            px, py = pad_world(tgt, pad)
            cx, cy = [pcbnew.ToMM(v) for v in (tgt.GetPosition().x, tgt.GetPosition().y)]
            if ref in [f"J{i}" for i in range(2, 12)] + ["J15"]:
                ux, uy = inward(cy)
            else:
                dx, dy = px - cx, py - cy
                if ref == "U1":
                    # pads sit on the package ring: use the ring side
                    pass
                if abs(dx) >= abs(dy):
                    ux, uy = (1 if dx > 0 else -1), 0
                else:
                    ux, uy = 0, (1 if dy > 0 else -1)
            gx, gy = px + ux * dist, py + uy * dist
            fp.SetPosition(V(gx, gy))
            if not free(fp, p["side"]):
                best = None
                for ring in range(1, 60):
                    r = ring * 0.4
                    cands = []
                    for a in range(0, 360, 15):
                        cands.append((gx + r * math.cos(math.radians(a)), gy + r * math.sin(math.radians(a))))
                    cands.sort(key=lambda c: (c[0] - px) ** 2 + (c[1] - py) ** 2)
                    for c in cands:
                        fp.SetPosition(V(*c))
                        if free(fp, p["side"]):
                            best = c
                            break
                    if best:
                        break
                if not best:
                    raise RuntimeError("no free spot for " + p["ref"])
        if p["side"] == "B":
            fp.Flip(fp.GetPosition(), True)
        placed[p["side"]].append(bbox_mm(fp))


def assign_nets(board, fps):
    nets = {}
    for name in sorted({n for p in D.PARTS for n in p["pins"].values() if n}):
        ni = pcbnew.NETINFO_ITEM(board, name)
        board.Add(ni)
        nets[name] = ni
    for p in D.PARTS:
        fp = fps[p["ref"]]
        for pad in fp.Pads():
            n = p["pins"].get(pad.GetNumber(), "")
            if n:
                pad.SetNet(nets[n])
    return nets


def track(board, nets, net, layer, pts, width):
    for a, b in zip(pts, pts[1:]):
        t = pcbnew.PCB_TRACK(board)
        t.SetStart(V(*a)); t.SetEnd(V(*b))
        t.SetWidth(MM(width)); t.SetLayer(layer)
        t.SetNet(nets[net])
        board.Add(t)


def route_usb(board, fps, nets):
    """Hand-routed USB 2.0 D+/D-: F.Cu over the solid DGND plane, no vias, no stubs.

    0.15 mm neck at the 0.35 mm-pitch chip pads, then 0.25 mm traces at 0.40 mm pitch (gap 0.15 mm,
    ~90 ohm differential on the 0.21 mm prepreg), fanned out to the connector pads at 45 degrees.
    """
    cj, cu = fps["J1"], fps["U1"]
    (xm, ym) = pad_world(cu, 14)          # D-  (upper)
    (_, yp) = pad_world(cu, 15)           # D+
    (xd, yd_m), (_, yd_p) = pad_world(cj, 2), pad_world(cj, 3)
    xd = pad_world(cj, 2)[0]
    ymid = (ym + yp) / 2
    ym2, yp2 = ymid - 0.2, ymid + 0.2
    xn = xm - 1.6                         # end of neck
    xf = 13.0                             # start of fan-out
    # D+ starts its 45-degree fan-out 0.17 mm earlier so the parallel diagonals keep a 0.15 mm gap
    for net, y0, y2, yd, xs in (("USB_DM", ym, ym2, yd_m, xf), ("USB_DP", yp, yp2, yd_p, xf + 0.17)):
        dy = yd - y2
        track(board, nets, net, pcbnew.F_Cu, [(xm, y0), (xn - 0.15, y2)], 0.15)
        track(board, nets, net, pcbnew.F_Cu, [(xn - 0.15, y2), (xs, y2), (xs - dy, yd), (xd, yd)], 0.25)


def add_zone(board, nets, net, layer, poly, prio, clearance=0.3):
    z = pcbnew.ZONE(board)
    z.SetLayer(layer)
    z.SetNet(nets[net])
    z.SetAssignedPriority(prio)
    z.SetLocalClearance(MM(clearance))
    z.SetPadConnection(pcbnew.ZONE_CONNECTION_THERMAL)
    z.SetMinThickness(MM(0.2))
    ol = pcbnew.SHAPE_LINE_CHAIN()
    for (x, y) in poly:
        ol.Append(MM(x), MM(y))
    ol.SetClosed(True)
    z.Outline().AddOutline(ol)
    board.Add(z)
    return z


def planes(board, nets):
    W, H = D.BOARD_W, D.BOARD_H
    # In1: DGND everywhere, AGND island over the audio half; the two are joined only through FB2
    add_zone(board, nets, "DGND", pcbnew.In1_Cu, [(0.3, 0.3), (W - 0.3, 0.3), (W - 0.3, H - 0.3), (0.3, H - 0.3)], 0)
    add_zone(board, nets, "AGND", pcbnew.In1_Cu, AGND_POLY, 1, clearance=0.4)
    # In2: +5V plane, with a 3V3_AUX island over the logic corner
    add_zone(board, nets, "+5V", pcbnew.In2_Cu, [(0.3, 0.3), (W - 0.3, 0.3), (W - 0.3, H - 0.3), (0.3, H - 0.3)], 0)
    add_zone(board, nets, "+3V3_AUX", pcbnew.In2_Cu, [(58, 28), (W - 0.8, 28), (W - 0.8, 56), (58, 56)], 1)


# AGND island on In1: the codec and everything audio (bottom jacks); DGND everywhere else. FB2 + C33 straddle the left edge.
AGND_POLY = [(26.0, 36.0), (48.0, 36.0), (48.0, 52.0), (57.0, 52.0), (57.0, 89.7), (4.0, 89.7), (4.0, 60.5), (26.0, 60.5)]


def inside(poly, x, y):
    n, c = len(poly), False
    for i in range(n):
        (x1, y1), (x2, y2) = poly[i], poly[(i + 1) % n]
        if (y1 > y) != (y2 > y) and x < (x2 - x1) * (y - y1) / (y2 - y1) + x1:
            c = not c
    return c


def check_ground_regions(fps):
    """Every AGND pad must sit over the AGND island and every DGND pad outside it (FB2/C33 straddle on purpose)."""
    bad = []
    for p in D.PARTS:
        if p["ref"] in ("FB2", "C33") or p["side"] == "B":
            continue
        for pad in fps[p["ref"]].Pads():
            n = p["pins"].get(pad.GetNumber(), "")
            if n in ("AGND", "DGND"):
                x, y = pcbnew.ToMM(pad.GetX()), pcbnew.ToMM(pad.GetY())
                if (n == "AGND") != inside(AGND_POLY, x, y):
                    bad.append("%s.%s %s at (%.1f,%.1f)" % (p["ref"], pad.GetNumber(), n, x, y))
    return bad


def mounting_holes(board):
    for i, (x, y) in enumerate(((3.2, 3.2), (D.BOARD_W - 3.2, 3.2), (3.2, D.BOARD_H - 3.2), (D.BOARD_W - 3.2, D.BOARD_H - 3.2))):
        fp = pcbnew.FootprintLoad(os.path.join(FPDIR, "MountingHole.pretty"), "MountingHole_3.2mm_M3")
        fp.SetReference("H%d" % (i + 1)); fp.Reference().SetVisible(False); fp.Value().SetVisible(False)
        fp.SetPosition(V(x, y))
        board.Add(fp)


def kludge_targets(fps):
    """(text, x, y, angle, justify) for every kludge pin label: outside the header, reading away from it."""
    out = []
    for ref, table in (("K1", D.KLUDGE_A), ("K2", D.KLUDGE_B)):
        fp = fps[ref]
        ys = [pad_world(fp, i + 1)[1] for i in range(len(table))]
        ytop = min(ys)
        for i, (label, net) in enumerate(table):
            x, y = pad_world(fp, i + 1)
            top = abs(y - ytop) < 0.1
            out.append((label, x, y + (-2.3 if top else 2.3),
                        pcbnew.GR_TEXT_H_ALIGN_LEFT if top else pcbnew.GR_TEXT_H_ALIGN_RIGHT))
    return out


def kludge_labels(board, fps):
    for label, x, y, just in kludge_targets(fps):
        t = pcbnew.PCB_TEXT(board)
        t.SetText(label)
        t.SetLayer(pcbnew.F_SilkS)
        t.SetTextSize(pcbnew.VECTOR2I(MM(0.8), MM(0.8)))
        t.SetTextThickness(MM(0.15))
        t.SetTextAngleDegrees(90)
        t.SetHorizJustify(just)
        t.SetPosition(V(x, y))
        board.Add(t)


def relabel(board):
    """Rename/move the kludge labels on a routed board (silkscreen only; nothing is removed).
    The only free text on the board is the kludge labels, so match each target to the nearest unused one."""
    fps = {f.GetReference(): f for f in board.GetFootprints()}
    texts = [pcbnew.Cast_to_PCB_TEXT(d) for d in board.GetDrawings() if d.GetClass() == "PCB_TEXT"]
    for label, x, y, just in kludge_targets(fps):
        t = min(texts, key=lambda t: (pcbnew.ToMM(t.GetPosition().x) - x) ** 2 + (pcbnew.ToMM(t.GetPosition().y) - y) ** 2)
        texts.remove(t)
        t.SetText(label)
        t.SetPosition(V(x, y))
        t.SetHorizJustify(just)


def text(board, s, x, y, layer=pcbnew.F_SilkS, size=0.9, angle=0):
    t = pcbnew.PCB_TEXT(board)
    t.SetText(s)
    t.SetPosition(V(x, y))
    t.SetLayer(layer)
    t.SetTextSize(pcbnew.VECTOR2I(MM(size), MM(size)))
    t.SetTextThickness(MM(0.15))
    t.SetTextAngleDegrees(angle)
    board.Add(t)


def write_project(out):
    """KiCad 9 keeps net classes and the design rules in the .kicad_pro, so write one next to the board."""
    import json
    cls = lambda name, w, c: dict(name=name, track_width=w, clearance=c, via_diameter=0.45, via_drill=0.2,
                                  diff_pair_width=0.25, diff_pair_gap=0.15, diff_pair_via_gap=0.25,
                                  microvia_diameter=0.3, microvia_drill=0.1, wire_width=6, bus_width=12, line_style=0,
                                  pcb_color="rgba(0, 0, 0, 0.000)", schematic_color="rgba(0, 0, 0, 0.000)")
    pro = {
        "meta": {"filename": os.path.basename(out)[:-len(".kicad_pcb")] + ".kicad_pro", "version": 3},
        "net_settings": {"classes": [cls("Default", 0.15, 0.127)], "meta": {"version": 3}, "net_colors": None,
                         "netclass_assignments": None, "netclass_patterns": []},
        "board": {"design_settings": {"rules": {
            "min_clearance": 0.127, "min_track_width": 0.075, "min_via_diameter": 0.4, "min_through_hole_diameter": 0.2,
            "min_copper_edge_clearance": 0.3, "min_text_height": 0.8, "min_text_thickness": 0.08,
            "min_silk_clearance": 0.0, "min_via_annular_width": 0.1, "min_hole_clearance": 0.2}}},
    }
    json.dump(pro, open(out[:-len(".kicad_pcb")] + ".kicad_pro", "w"), indent=2)


def main():
    out = os.path.join(HERE, "cm6646_rig_interface.kicad_pcb")
    if "--out" in sys.argv:
        out = sys.argv[sys.argv.index("--out") + 1]
    board = pcbnew.BOARD()
    setup_board(board)
    outline(board)
    fps = {}
    for p in D.PARTS:
        fp = load_fp(p["fp"])
        fp.SetReference(p["ref"])
        fp.SetValue(p["value"])
        fp.Value().SetVisible(False)
        fp.Reference().SetTextSize(pcbnew.VECTOR2I(MM(0.8), MM(0.8)))
        fp.Reference().SetTextThickness(MM(0.15))
        if (p["ref"][0] in "RCD" or p["ref"].startswith("FB")) and p["side"] == "F":
            fp.Reference().SetLayer(pcbnew.F_Fab)   # keep silkscreen clean
        fps[p["ref"]] = fp
        board.Add(fp)
    place_all(board, fps)
    nets = assign_nets(board, fps)
    for msg in check_ground_regions(fps):
        print("GROUND REGION MISMATCH:", msg)
    route_usb(board, fps, nets)
    planes(board, nets)
    mounting_holes(board)
    kludge_labels(board, fps)
    print("placed", len(fps), "parts,", len(nets), "nets")
    board.Save(out)
    add_stackup(out)
    write_project(out)
    return board, fps, nets


if __name__ == "__main__":
    main()
