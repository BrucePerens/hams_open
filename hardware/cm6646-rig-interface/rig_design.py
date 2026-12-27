# SPDX-License-Identifier: AGPL-3.0-or-later
"""CM6646 rig interface: the whole design as data (parts, footprints, nets, placement).

Everything else (board, schematic, netlist, BOM, pin tables) is generated from this one file,
so the board, the schematic and the documentation cannot disagree.  Net names are the contract.

Placement coordinates are millimetres on a 100 x 80 mm board, origin top-left, y down.
`near=(ref, pad, distance)` puts a passive next to a pad of another part (decoupling).
"""

BOARD_W, BOARD_H = 100.0, 90.0

R = "Resistor_SMD:R_0603_1608Metric"
C = "Capacitor_SMD:C_0603_1608Metric"
C8 = "Capacitor_SMD:C_0805_2012Metric"
L8 = "Inductor_SMD:L_0805_2012Metric"
TVS = "Diode_SMD:D_SOD-323"
JACK = "Connector_Audio:Jack_3.5mm_CUI_SJ1-3533NG_Horizontal"
SOCK3 = "Connector_PinSocket_2.54mm:PinSocket_1x03_P2.54mm_Vertical"
HDR2X10 = "Connector_PinHeader_2.54mm:PinHeader_2x10_P2.54mm_Vertical"
HDR1X6 = "Connector_PinHeader_2.54mm:PinHeader_1x06_P2.54mm_Vertical"
SOP4 = "Package_SO:SOP-4_3.8x4.1mm_P2.54mm"
SOT235 = "Package_TO_SOT_SMD:SOT-23-5"

PARTS = []


def part(ref, sym, fp, value, pins, at=None, rot=0, near=None, dnp=False, mpn="", desc="", side="F"):
    PARTS.append(dict(ref=ref, sym=sym, fp=fp, value=value, pins={str(k): v for k, v in pins.items()},
                      at=at, rot=rot, near=near, dnp=dnp, mpn=mpn, desc=desc, side=side))


def res(ref, value, a, b, **kw):
    part(ref, "Device:R", R, value, {1: a, 2: b}, **kw)


def cap(ref, value, a, b, fp=C, **kw):
    part(ref, "Device:C", fp, value, {1: a, 2: b}, **kw)


def tvs(ref, net, gnd, **kw):
    part(ref, "Device:D_TVS", TVS, "ESD TVS bidirectional 6V", {1: net, 2: gnd},
         mpn="e.g. ESD9B5.0ST5G / PESD5V0S1BL (SOD-323 class)", **kw)


# ---------------------------------------------------------------- USB + power
part("J1", "Connector:USB_B_Micro", "Connector_USB:USB_Micro-B_Amphenol_10118194_Horizontal", "USB Micro-B",
     {1: "VBUS", 2: "USB_DM", 3: "USB_DP", 4: "", 5: "DGND", 6: "SHIELD"}, at=(4.5, 45.0), rot=270,
     desc="Host USB. ID not connected (device only).")
res("R1", "1M", "SHIELD", "DGND", near=("J1", "6", 4.0))
cap("C1", "4.7nF", "SHIELD", "DGND", near=("J1", "6", 6.0))
part("F1", "Device:Polyfuse", "Fuse:Fuse_1206_3216Metric", "500mA PTC", {1: "VBUS", 2: "+5V"}, at=(14.0, 33.0), rot=90)
tvs("D1", "VBUS", "DGND", near=("J1", "1", 5.0))
cap("C2", "0.1uF", "VBUS", "DGND", near=("J1", "1", 3.5))  # appnote: 0.1uF on cable PWR line at the connector
cap("C3", "10uF", "+5V", "DGND", fp=C8, at=(14.0, 38.0))
part("FB1", "Device:FerriteBead", L8, "FB 600R@100MHz", {1: "+5V", 2: "+5VA"}, at=(21.5, 50.0))
cap("C4", "10uF", "+5VA", "AGND", fp=C8, at=(28.5, 50.5))
part("U2", "Regulator_Linear:AP2204K-1.5:AP2112K-3.3", SOT235, "AP2112K-3.3",
     {1: "+5V", 2: "DGND", 3: "+5V", 4: "", 5: "+3V3_AUX"}, at=(15.0, 58.0),
     mpn="AP2112K-3.3TRG1", desc="Board 3.3 V for bridge, level logic and pull-ups (chip LDOs are only 20-30 mA).")
cap("C5", "1uF", "+5V", "DGND", near=("U2", "1", 2.8))
cap("C6", "0.1uF", "+5V", "DGND", near=("U2", "1", 4.2))
cap("C7", "1uF", "+3V3_AUX", "DGND", near=("U2", "5", 2.8))
cap("C8", "0.1uF", "+3V3_AUX", "DGND", near=("U2", "5", 4.2))
part("FB2", "Device:FerriteBead", L8, "FB 600R@100MHz", {1: "AGND", 2: "DGND"}, at=(26.0, 56.0), rot=180,
     desc="The ONE AGND/DGND join point (appnote Fig.2). Sits on the plane-split bridge.")

# ---------------------------------------------------------------- CM6646
CM_PINS = {  # number: (name, net)
    1: ("XRSTO", "RSTO"), 2: ("XRSTN", "RSTN"),
    3: ("XGPIO_0", "PTT1_DRV"), 4: ("XGPIO_1", "AMPKEY_DRV"), 5: ("XGPIO_2", "CW_DRV"), 6: ("XGPIO_3", "GPIO3"),
    7: ("XSPDIFO", "SPDIF_OUT"), 8: ("VCC12", "+1V2D"), 9: ("XGPIO_4", "PTT_IN"), 10: ("XGPIO_5", "BRIDGE_IRQ"),
    11: ("XGPIO_6", "GPIO6"), 12: ("XROM", "XROM"), 13: ("GNDHSRT", "AGND"),
    14: ("USB_DM", "USB_DM"), 15: ("USB_DP", "USB_DP"), 16: ("VCC33", "+3V3D"),
    17: ("CHP_N_BULK", "CHPB_N"), 18: ("BULK_1V8", "+1V8_BULK"), 19: ("CHP_P_BULK", "CHPB_P"),
    20: ("XD5V_XA5V", "+5VA"), 21: ("XLDO_D1V8", "+1V8_LDO"), 22: ("XLDO_D3V3", "+3V3D"),
    23: ("XLDO_A3V8", "+3V8A"), 24: ("XLDO_D1V2", "+1V2D"), 25: ("XLDO_A3V3", "+3V3A"),
    26: ("XAGND", "AGND"), 27: ("XMIC2_BIAS", "MIC2_BIAS"), 28: ("XMIC2", "MIC2_IN"),
    29: ("XMIC1", "MIC1_IN"), 30: ("XMIC1_BIAS", "MIC1_BIAS"), 31: ("XVRP_PAD", "VRP"),
    32: ("XVREF", "VREF"), 33: ("XMICJD", ""), 34: ("XSLEEVE", ""),
    35: ("XAGND", "AGND"), 36: ("XRING2", ""), 37: ("XD1V8_VNEG", "+1V8_BULK"),
    38: ("CHP_P_NEG", "CHPN_P"), 39: ("CHP_N_NEG", "CHPN_N"), 40: ("XVNEG_HPR/L", "VNEG"),
    41: ("XHPR", "HPR"), 42: ("XHPL", "HPL"), 43: ("XA1V8_HPR/L", "+1V8_LDO"),
    44: ("XTEST", "AGND"), 45: ("XMSCL", "I2C_SCL"), 46: ("XMSDA", "I2C_SDA"),
    47: ("XSSCL", "I2CS_SCL"), 48: ("XSSDA", "I2CS_SDA"), 49: ("EP", "AGND"),
}
part("U1", "hams:CM6646", "hams:QFN-48-1EP_5x5mm_P0.35mm_10-14-10-14_EP3.7x3.7mm", "CM6646",
     {k: v[1] for k, v in CM_PINS.items()}, at=(38.0, 45.0), rot=270, mpn="CM6646 (C-Media)",
     desc="USB 2.0 HS audio codec, QFN-48 5x5, pitch 0.35.")

# bypass / filter caps at the chip (values from the appnote: >=10uF bulk + 0.1uF, 1-47uF on VREF)
cap("C10", "4.7uF", "+1V8_BULK", "AGND", near=("U1", "18", 4.0), fp=C8)
cap("C11", "0.1uF", "+1V8_BULK", "AGND", near=("U1", "37", 4.0))
cap("C12", "1uF", "+1V2D", "AGND", near=("U1", "8", 4.0))
cap("C13", "0.1uF", "+1V2D", "AGND", near=("U1", "24", 4.0))
cap("C14", "1uF", "+3V3D", "AGND", near=("U1", "16", 4.0), side="B")
cap("C15", "0.1uF", "+3V3D", "AGND", near=("U1", "22", 4.0))
cap("C16", "1uF", "+3V8A", "AGND", near=("U1", "23", 4.0))
cap("C17", "1uF", "+3V3A", "AGND", near=("U1", "25", 4.0))
cap("C18", "1uF", "+1V8_LDO", "AGND", near=("U1", "21", 4.0))
cap("C19", "0.1uF", "+5VA", "AGND", near=("U1", "20", 4.0))
cap("C20", "1uF", "CHPB_P", "CHPB_N", near=("U1", "19", 4.0))
cap("C21", "1uF", "CHPN_P", "CHPN_N", near=("U1", "38", 4.0))
cap("C22", "1uF", "VNEG", "AGND", near=("U1", "40", 4.0))
cap("C23", "10uF", "VREF", "AGND", near=("U1", "32", 4.0), fp=C8)
cap("C24", "0.1uF", "VREF", "AGND", near=("U1", "32", 5.8))
cap("C25", "10uF", "VRP", "AGND", near=("U1", "31", 4.0), fp=C8)
cap("C26", "0.1uF", "VRP", "AGND", near=("U1", "31", 5.8))
cap("C27", "0.1uF", "RSTN", "AGND", near=("U1", "2", 4.0))
cap("C28", "1uF", "MIC2_BIAS", "AGND", near=("U1", "27", 4.0))
cap("C29", "10uF", "+5VA", "AGND", fp=C8, near=("U1", "20", 6.0))

cap("C33", "0.1uF", "AGND", "DGND", at=(26.0, 41.0), rot=180)  # HF return stitch where the USB pair crosses the plane split
# I2C master bus and pull-ups (pull-ups to the board rail)
res("R2", "4.7k", "I2C_SCL", "+3V3_AUX", near=("U1", "45", 4.6))
res("R3", "4.7k", "I2C_SDA", "+3V3_AUX", near=("U1", "46", 4.6))

# ---------------------------------------------------------------- GPIO pull-ups for the inputs (chip pulls down 50k)
# key/paddle inputs are on the SC16IS752 GPIO expander (bridge IO1/IO2): pull-ups to the bridge rail
res("R4", "4.7k", "KEY_DIT", "+3V3_AUX", near=("U3", "19", 3.0))
res("R5", "4.7k", "KEY_DAH", "+3V3_AUX", near=("U3", "20", 3.0))
res("R6", "4.7k", "PTT_IN", "+3V3D", near=("U1", "9", 4.6))
res("R7", "10k", "BRIDGE_IRQ", "+3V3D", near=("U1", "10", 4.6))
cap("C30", "100nF", "KEY_DIT", "DGND", near=("U3", "19", 4.6))
cap("C31", "100nF", "KEY_DAH", "DGND", near=("U3", "20", 4.6))
cap("C32", "100nF", "PTT_IN", "DGND", near=("J2", "T", 7.5))

# ---------------------------------------------------------------- jack row (top edge = control, bottom edge = audio)
JT = 5.8   # jack origin offset from the edge (opening faces the edge)
def jack(ref, name, x, edge, pins, desc=""):
    y = JT if edge == "top" else BOARD_H - JT
    rot = 0 if edge == "top" else 180
    part(ref, "Connector_Audio:AudioJack3", JACK, name, pins, at=(x, y), rot=rot, desc=desc)

# control jacks (top edge)
jack("J2", "3.5mm PTT in (TS)", 12, "top", {"S": "DGND", "T": "PTT_JACK", "R": ""},
     "Foot/hand PTT switch: tip = PTT, sleeve = ground.")
jack("J3", "3.5mm key in (TRS)", 22, "top", {"S": "DGND", "T": "KEY_DIT_J", "R": "KEY_DAH_J"},
     "Straight key: tip+sleeve. Paddle: tip = dit, ring = dah.")
jack("J4", "3.5mm CI-V (TS)", 34, "top", {"S": "DGND", "T": "CIV_J", "R": ""}, "Icom CI-V remote jack, tip = bus, sleeve = ground.")
jack("J5", "3.5mm PTT out 1 (TS)", 46, "top", {"S": "PTT1_B", "T": "PTT1_A", "R": ""},
     "Isolated, polarity-free contact (PhotoMOS). Tip/sleeve are the two switch terminals, NOT a ground.")
jack("J6", "3.5mm amp KEY out (TS)", 58, "top", {"S": "AMPKEY_B", "T": "AMPKEY_A", "R": ""},
     "Isolated polarity-free per-transmission amplifier T/R key (timing-critical, native GPIO).")
jack("J7", "3.5mm CW key out (TS)", 70, "top", {"S": "CW_B", "T": "CW_A", "R": ""},
     "Isolated, polarity-free keyer contact for the rig KEY jack.")
jack("J15", "3.5mm amp ENABLE out (TS)", 82, "top", {"S": "AMPEN_B", "T": "AMPEN_A", "R": ""},
     "Isolated polarity-free steady amplifier operate/standby enable (latched level, via I2C expander).")
# audio jacks (bottom edge)
jack("J8", "3.5mm mic in (TRS)", 14, "bottom", {"S": "AGND", "T": "MIC_J", "R": ""}, "Electret/dynamic mic, tip = signal + bias, sleeve = ground.")
jack("J9", "3.5mm speaker/phones out (TRS)", 26, "bottom", {"S": "AGND", "T": "SPK_J", "R": "SPK_J"},
     "From the cap-less headphone driver, left channel on tip and ring.")
jack("J10", "3.5mm rig RX audio in (TS)", 38, "bottom", {"S": "AGND", "T": "RXA_J", "R": ""}, "Radio line/data-port output into the ADC.")
jack("J11", "3.5mm rig TX audio out (TS)", 50, "bottom", {"S": "AGND", "T": "TXA_J", "R": ""}, "DAC right channel to the radio data/mic input.")

# ---- control-side protection and conditioning
for i, (ref_r, ref_t, jnet, gnet) in enumerate([("R10", "D10", "PTT_JACK", "PTT_IN"), ("R11", "D11", "KEY_DIT_J", "KEY_DIT"),
                                                ("R12", "D12", "KEY_DAH_J", "KEY_DAH")]):
    res(ref_r, "1k", jnet, gnet, near=({"PTT_JACK": "J2", "KEY_DIT_J": "J3", "KEY_DAH_J": "J3"}[jnet], "T" if jnet != "KEY_DAH_J" else "R", 4.5))
    tvs(ref_t, jnet, "DGND", near=({"PTT_JACK": "J2", "KEY_DIT_J": "J3", "KEY_DAH_J": "J3"}[jnet], "T" if jnet != "KEY_DAH_J" else "R", 3.0))

# PhotoMOS outputs: GPIO -> 560R -> LED, switch pair to the jack. Output TVS (bidirectional) across the contact.
for n, (drv, a, b, jref) in enumerate([("PTT1_DRV", "PTT1_A", "PTT1_B", "J5"), ("AMPKEY_DRV", "AMPKEY_A", "AMPKEY_B", "J6"),
                                       ("CW_DRV", "CW_A", "CW_B", "J7"), ("AMPEN_DRV", "AMPEN_A", "AMPEN_B", "J15")]):
    u = "U%d" % (10 + n)
    part(u, "Relay_SolidState:CPC1017N", SOP4, "CPC1017N", {1: "LEDA_" + drv, 2: "DGND", 3: a, 4: b},
         near=(jref, "T", 7.5), mpn="CPC1017N (or any 1-Form-A PhotoMOS, SOP-4, >=60V/>=100mA)",
         desc="Isolated polarity-free open contact; replaces opto + diode bridge.")
    res("R%d" % (60 + n), "560", drv, "LEDA_" + drv, near=(u, "1", 3.5))
    tvs("D%d" % (60 + n), a, b, near=(jref, "T", 3.0))
    # the TVS across the contact has no ground reference: it is wired between the two switch terminals

# ---- CI-V: UART-B TX -> open-drain buffer -> bus; bus -> Schmitt buffer -> UART-B RX
part("U8", "74xGxx:74LVC1G07", SOT235, "74LVC1G07", {1: "", 2: "CIV_TXD", 3: "DGND", 4: "CIV_BUS", 5: "+3V3_AUX"},
     near=("J4", "T", 8.0), mpn="74LVC1G07GW", desc="Non-inverting open-drain driver, 5 V tolerant output.")
part("U9", "74xGxx:74LVC1G17", SOT235, "74LVC1G17", {1: "", 2: "CIV_RX_IN", 3: "DGND", 4: "CIV_RXD", 5: "+3V3_AUX"},
     near=("J4", "T", 14.0), mpn="74LVC1G17GW", desc="Schmitt buffer, 5 V tolerant input (CI-V bus up to 5.5 V).")
res("R16", "100", "CIV_BUS", "CIV_J", near=("J4", "T", 4.5))
res("R17", "10k", "CIV_BUS", "CIV_RX_IN", near=("U9", "2", 3.0))
res("R18", "4.7k", "CIV_BUS", "+3V3_AUX", near=("U8", "4", 3.0), dnp=True,
    desc="Bus pull-up. DNP: the Icom radio supplies its own pull-up. Fit only for bench use.")
tvs("D16", "CIV_J", "DGND", near=("J4", "T", 3.0))

# ---------------------------------------------------------------- SC16IS752 dual UART on the CM6646 I2C master (CAT + CI-V)
part("U3", "Interface_UART:SC16IS752IPW", "Package_SO:TSSOP-28_4.4x9.7mm_P0.65mm", "SC16IS752IPW",
     {1: "CAT_RTS_T", 2: "CAT_CTS_T", 3: "CAT_TXD_T", 4: "CAT_RXD_T", 5: "BRIDGE_RESET", 6: "XT1", 7: "XT2",
      8: "+3V3_AUX", 9: "+3V3_AUX", 10: "DGND", 11: "DGND", 12: "", 13: "I2C_SCL", 14: "I2C_SDA",
      15: "BRIDGE_IRQ", 16: "", 17: "", 18: "AMPEN_DRV", 19: "KEY_DIT", 20: "KEY_DAH", 21: "BR_IO3",
      22: "DGND", 23: "CIV_TXD", 24: "CIV_RXD", 25: "BR_IO4", 26: "BR_IO5", 27: "BR_IO6", 28: "BR_IO7"},
     at=(70.0, 45.0), rot=90, mpn="SC16IS752IPW,112",
     desc="I2C address 0x9A, 7-bit 0x4D (A1=A0=GND), I2C mode (I2C/SPI# high). UART A = CAT, UART B = CI-V.")
cap("C40", "0.1uF", "+3V3_AUX", "DGND", near=("U3", "8", 2.8))
cap("C41", "1uF", "+3V3_AUX", "DGND", near=("U3", "8", 4.4))
res("R20", "10k", "BRIDGE_RESET", "+3V3_AUX", near=("U3", "5", 3.0))
part("Y1", "Device:Crystal_GND24", "Crystal:Crystal_SMD_3225-4Pin_3.2x2.5mm", "14.7456MHz",
     {1: "XT1", 2: "DGND", 3: "XT2", 4: "DGND"}, near=("U3", "7", 6.0), mpn="14.7456 MHz 3225 CL=18pF",
     desc="Bridge clock; 14.7456 MHz gives exact standard baud rates to 921600.")
cap("C42", "18pF", "XT1", "DGND", near=("Y1", "1", 3.5))
cap("C43", "18pF", "XT2", "DGND", near=("Y1", "3", 3.5))

# CAT RS-232 level shifter (3.3 V, +/-15 kV ESD on the line pins)
part("U4", "Interface_UART:MAX232:MAX3232", "Package_SO:SOIC-16_3.9x9.9mm_P1.27mm", "MAX3232E",
     {1: "M_C1P", 2: "M_VSP", 3: "M_C1N", 4: "M_C2P", 5: "M_C2N", 6: "M_VSN", 7: "CAT_RTS", 8: "CAT_CTS",
      9: "CAT_CTS_T", 10: "CAT_RTS_T", 11: "CAT_TXD_T", 12: "CAT_RXD_T", 13: "CAT_RXD", 14: "CAT_TXD",
      15: "DGND", 16: "+3V3_AUX"}, at=(86.0, 45.0), rot=90, mpn="MAX3232EIDR / TRS3232EIDR",
      desc="T1/R1 = TXD/RXD, T2/R2 = RTS/CTS. RS-232 levels; TTL taps on the kludge area.")
cap("C44", "0.1uF", "M_C1P", "M_C1N", near=("U4", "1", 3.5))
cap("C45", "0.1uF", "M_C2P", "M_C2N", near=("U4", "4", 3.5))
cap("C46", "0.1uF", "M_VSP", "+3V3_AUX", near=("U4", "2", 3.5))
cap("C47", "0.1uF", "M_VSN", "DGND", near=("U4", "6", 3.5))
cap("C48", "0.1uF", "+3V3_AUX", "DGND", near=("U4", "16", 3.5))
part("J12", "Connector_Generic:Conn_01x06", HDR1X6, "CAT RS-232",
     {1: "CAT_TXD", 2: "CAT_RXD", 3: "CAT_RTS", 4: "CAT_CTS", 5: "DGND", 6: ""}, at=(95.0, 22.0), rot=0,
     desc="1 TXD (to rig RXD), 2 RXD (from rig TXD), 3 RTS, 4 CTS, 5 GND, 6 NC. Wire to a DE-9 / mini-DIN of your rig.")

# ---------------------------------------------------------------- audio
# mic: bias via 2.2k (datasheet RMIN), coupling cap, protection
res("R30", "2.2k", "MIC2_BIAS", "MIC_J", near=("J8", "T", 5.0))
cap("C50", "1uF", "MIC_J", "MIC2_IN", near=("U1", "28", 4.2), fp=C8)
tvs("D30", "MIC_J", "AGND", near=("J8", "T", 3.0))
# speaker/phones: HPL -> 33R cascade (datasheet recommends 33R for 32R loads) -> jack
res("R31", "33", "HPL", "SPK_J", near=("J9", "T", 5.0))
tvs("D31", "SPK_J", "AGND", near=("J9", "T", 3.0))
# rig TX audio: HPR -> 33R -> pluggable pad -> DC-block -> TVS -> jack
res("R32", "33", "HPR", "TX_PADIN", near=("U1", "41", 3.0), side="B")
part("J13", "Connector_Generic:Conn_01x03", SOCK3, "TX level pad socket",
     {1: "TX_PADIN", 2: "TX_PADOUT", 3: "AGND"}, at=(52.0, 62.0), rot=0,
     desc="Plug in a pad module: series Rs between pins 1-2, shunt Rp from pin 2 to pin 3.")
cap("C51", "1uF", "TX_PADOUT", "TXA_J", near=("J11", "T", 8.0), fp=C8)
res("R33", "100", "TXA_J", "TXA_JP", near=("J11", "T", 5.5))
tvs("D32", "TXA_JP", "AGND", at=(56.0, 67.0), rot=90)
# rig RX audio: jack -> TVS -> 100R -> pluggable pad -> DC-block -> MIC1 (line level through the mic PGA)
part("J14", "Connector_Generic:Conn_01x03", SOCK3, "RX level pad socket",
     {1: "RX_PADIN", 2: "RX_PADOUT", 3: "AGND"}, at=(40.0, 62.0), rot=0,
     desc="Same pad scheme on the receive side.")
res("R34", "100", "RXA_J", "RX_PADIN", near=("J10", "T", 5.5))
tvs("D33", "RXA_J", "AGND", near=("J10", "T", 3.0))
cap("C52", "1uF", "RX_PADOUT", "MIC1_IN", near=("U1", "29", 4.2), fp=C8)

# ---------------------------------------------------------------- kludge / prototyping area
KLUDGE_A = [  # (label, net)
    ("G0/SCLK", "PTT1_DRV"), ("G1/MOSI", "AMPKEY_DRV"), ("G2/MISO", "CW_DRV"),
    ("G3/CS0", "GPIO3"), ("G4/PWM5", "PTT_IN"), ("G5/PWM6", "BRIDGE_IRQ"),
    ("G6", "GPIO6"), ("I2C_SCL", "I2C_SCL"), ("I2C_SDA", "I2C_SDA"),
    ("SSCL", "I2CS_SCL"), ("SSDA", "I2CS_SDA"), ("RSTO", "RSTO"), ("RSTN", "RSTN"),
    ("SPDIF", "SPDIF_OUT"), ("MIC1BIAS", "MIC1_BIAS"), ("3V3AUX", "+3V3_AUX"),
    ("+5V", "+5V"), ("DGND", "DGND"), ("DGND", "DGND"), ("XROM", "XROM"),
]
KLUDGE_B = [
    ("B_IO3", "BR_IO3"), ("B_IO4", "BR_IO4"),
    ("B_IO5", "BR_IO5"), ("B_IO6", "BR_IO6"), ("B_IO7", "BR_IO7"), ("BR_RST", "BRIDGE_RESET"),
    ("UA_TXD", "CAT_TXD_T"), ("UA_RXD", "CAT_RXD_T"), ("UA_RTS", "CAT_RTS_T"), ("UA_CTS", "CAT_CTS_T"),
    ("UB_TXD", "CIV_TXD"), ("UB_RXD", "CIV_RXD"), ("+3V3D", "+3V3D"), ("3V3AUX", "+3V3_AUX"),
    ("DGND", "DGND"), ("DGND", "DGND"), ("DGND", "DGND"), ("DGND", "DGND"), ("DGND", "DGND"), ("DGND", "DGND"),
]
K1_AT = (83.0, 60.0)   # 2x10 header, pins run down
K2_AT = (83.0, 80.0)
part("K1", "Connector_Generic:Conn_02x10_Odd_Even", HDR2X10, "KLUDGE A (chip GPIO / I2C / misc)",
     {i + 1: n for i, (_, n) in enumerate(KLUDGE_A)}, at=K1_AT, rot=270, desc="Labelled in silkscreen; odd pins left column.")
part("K2", "Connector_Generic:Conn_02x10_Odd_Even", HDR2X10, "KLUDGE B (bridge GPIO / UART taps)",
     {i + 1: n for i, (_, n) in enumerate(KLUDGE_B)}, at=K2_AT, rot=270, desc="Labelled in silkscreen.")
