// SPDX-License-Identifier: AGPL-3.0-or-later
//! Rig descriptions: the per-model data that drives both a protocol engine and the virtual rig
//! that stands in for the model in tests.
//!
//! This is the in-memory form. The TOML file format, with provenance and `verified` fields, is
//! [`crate::rigfile`], which deserialises into these structs (the shipped files are in `rigs/`).
//! The two built-in descriptions below come from `tools/rig_simulator.py` and the relay's CI-V
//! and TS-2000 bridges (our own code); they are **not** verified against any radio.

use std::time::Duration;

use crate::capability::{Capability, CapabilitySet};
use crate::units::{Hz, Level, Mode};

// [@ANCHOR: radioctl_core_description_family]
/// A protocol family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Family {
    /// Icom CI-V, binary frames.
    IcomCiv,
    /// Kenwood-style ASCII commands ended by `;`.
    KenwoodAscii,
    /// Elecraft K3/KX3/KX2 ASCII commands ended by `;` (Kenwood-like, with its own replies).
    ElecraftAscii,
    /// Yaesu "newcat" ASCII commands ended by `;` (FT-991A, FTDX10, FTDX101).
    YaesuNewcat,
    /// Yaesu legacy five-byte binary CAT blocks (FT-817, FT-857, FT-897).
    YaesuLegacy,
    /// FlexRadio SmartSDR API: line text over TCP (FLEX-6000 and later).
    Flex,
    /// OpenHPSDR (ANAN, Hermes) over UDP, control plane only (Protocol 1 or 2).
    Hpsdr,
    /// One receive channel of a ka9q-radio `radiod` (RX-888 and the other front ends it drives), a
    /// receive-only virtual rig. No family block; the `radiod` group and channel are transport
    /// settings (`radiod_io`).
    Radiod,
    /// Kenwood handheld and mobile ASCII commands ended by a carriage return (TH-D7, TM-D710, ...).
    KenwoodHh,
    /// Vendor serial protocols of the smaller makers (Ten-Tec, Drake, Racal, ...): one engine
    /// per protocol, chosen by [`VendorParams::protocol`].
    SerialVendor,
    /// Receivers, scanners and marine radios with a line or frame protocol of their own
    /// (AOR, Uniden, JRC, Rohde and Schwarz, Icom PCR and marine); see [`ReceiverProtocol`].
    Receiver,
    /// USB radios and SDR boards that speak vendor control requests or HID reports (Si570 kits,
    /// FUNcube, FiFi-SDR, ...). Described, but without an engine: radioctl has no USB control or
    /// HID transport yet.
    UsbDevice,
}

// [@ANCHOR: radioctl_core_description_vendor_protocol]
/// The protocol of a [`Family::SerialVendor`] rig; each has its own engine file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VendorProtocol {
    /// Ten-Tec (`tentec.rs`): Orion/Eagle ASCII, Argonaut/Jupiter/Omni VII binary.
    Tentec,
    /// Drake R-8A and R-8B receivers (`drake.rs`).
    Drake,
    /// Alinco DX-77 and DX-SR8 (`alinco.rs`).
    Alinco,
    /// Racal RA6790/GM, RA3702 and Ten-Tec RX-331 and RX-340 receivers (`racal.rs`).
    Racal,
    /// CommRadio CTX-10: CRC-framed binary on a 3 Mbaud line (`commradio.rs`).
    Commradio,
    /// ADAT ADT-200A: `$`-prefixed ASCII commands (`adat.rs`).
    Adat,
    /// GomSpace GS100 ground-station transceiver: a shell with a prompt (`gomspace.rs`).
    Gomspace,
    /// HobbyPCB RS-HFIQ: `*`-prefixed ASCII commands (`rshfiq.rs`).
    Rshfiq,
    /// RFT EKD-500 receiver: a set-only ASCII frequency command (`rft.rs`).
    Rft,
    /// SAT-Schneider DRT1 DRM receiver: tuned by clocking a DDS through the RTS, DTR and break
    /// lines, no bytes (`drt1.rs`).
    Drt1,
    /// Philips PRM8060 / PRM80 family: a prompt-driven console (`prm80.rs`).
    Prm80,
    /// Skanti TRP8000 and TRP 8255 S R (`skanti.rs`).
    Skanti,
    /// Barrett 950, 2050 and 4050 (`barrett.rs`).
    Barrett,
    /// CODAN Envoy and NGT (`codan.rs`).
    Codan,
    /// Kachina 505DSP (`kachina.rs`).
    Kachina,
    /// Lowe HF-235 (`lowe.rs`).
    Lowe,
    /// Guohe PMR-171 (`guohe.rs`).
    Guohe,
    /// Dorji DRA818U and DRA818V modules (`dorji.rs`).
    Dorji,
    /// TAPR DSP-10 (`dsp10.rs`).
    Dsp10,
    /// MDS 4710 and 9710 data radios (`mds.rs`).
    Mds,
    /// Elecraft XG3 signal source (`xg3.rs`).
    Xg3,
    /// SigFox Transfox transverter controller (`transfox.rs`).
    Transfox,
    /// Ten-Tec TT-585 Paragon (`paragon.rs`).
    Paragon,
    /// Motorola MICOM 2 and 3 (`micom.rs`).
    Micom,
    /// N2ADR HiQSDR UDP control frame (`hiqsdr.rs`).
    Hiqsdr,
    /// Watkins-Johnson WJ-8888 (`wj.rs`).
    Wj,
    /// AnyTone D578A (`anytone.rs`).
    Anytone,
}

impl VendorProtocol {
    // [@ANCHOR: radioctl_core_vendorprotocol_from_name]
    /// The protocol with a file-format name.
    pub fn from_name(name: &str) -> Option<VendorProtocol> {
        match name {
            "tentec" => Some(VendorProtocol::Tentec),
            "drake" => Some(VendorProtocol::Drake),
            "alinco" => Some(VendorProtocol::Alinco),
            "racal" => Some(VendorProtocol::Racal),
            "commradio" => Some(VendorProtocol::Commradio),
            "adat" => Some(VendorProtocol::Adat),
            "gomspace" => Some(VendorProtocol::Gomspace),
            "rshfiq" => Some(VendorProtocol::Rshfiq),
            "rft" => Some(VendorProtocol::Rft),
            "drt1" => Some(VendorProtocol::Drt1),
            "prm80" => Some(VendorProtocol::Prm80),
            "skanti" => Some(VendorProtocol::Skanti),
            "barrett" => Some(VendorProtocol::Barrett),
            "codan" => Some(VendorProtocol::Codan),
            "kachina" => Some(VendorProtocol::Kachina),
            "lowe" => Some(VendorProtocol::Lowe),
            "guohe" => Some(VendorProtocol::Guohe),
            "dorji" => Some(VendorProtocol::Dorji),
            "dsp10" => Some(VendorProtocol::Dsp10),
            "mds" => Some(VendorProtocol::Mds),
            "xg3" => Some(VendorProtocol::Xg3),
            "transfox" => Some(VendorProtocol::Transfox),
            "paragon" => Some(VendorProtocol::Paragon),
            "micom" => Some(VendorProtocol::Micom),
            "hiqsdr" => Some(VendorProtocol::Hiqsdr),
            "wj" => Some(VendorProtocol::Wj),
            "anytone" => Some(VendorProtocol::Anytone),
            _ => None,
        }
    }

    // [@ANCHOR: radioctl_core_vendorprotocol_name]
    /// The file-format name.
    pub fn name(self) -> &'static str {
        match self {
            VendorProtocol::Tentec => "tentec",
            VendorProtocol::Drake => "drake",
            VendorProtocol::Alinco => "alinco",
            VendorProtocol::Racal => "racal",
            VendorProtocol::Commradio => "commradio",
            VendorProtocol::Adat => "adat",
            VendorProtocol::Gomspace => "gomspace",
            VendorProtocol::Rshfiq => "rshfiq",
            VendorProtocol::Rft => "rft",
            VendorProtocol::Drt1 => "drt1",
            VendorProtocol::Prm80 => "prm80",
            VendorProtocol::Skanti => "skanti",
            VendorProtocol::Barrett => "barrett",
            VendorProtocol::Codan => "codan",
            VendorProtocol::Kachina => "kachina",
            VendorProtocol::Lowe => "lowe",
            VendorProtocol::Guohe => "guohe",
            VendorProtocol::Dorji => "dorji",
            VendorProtocol::Dsp10 => "dsp10",
            VendorProtocol::Mds => "mds",
            VendorProtocol::Xg3 => "xg3",
            VendorProtocol::Transfox => "transfox",
            VendorProtocol::Paragon => "paragon",
            VendorProtocol::Micom => "micom",
            VendorProtocol::Hiqsdr => "hiqsdr",
            VendorProtocol::Wj => "wj",
            VendorProtocol::Anytone => "anytone",
        }
    }
}

// [@ANCHOR: radioctl_core_description_vendor_params]
/// Parameters of a [`Family::SerialVendor`] rig.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VendorParams {
    /// The protocol (engine file).
    pub protocol: VendorProtocol,
    /// The model variant inside the protocol (`orion`, `argonaut`, ...); the engine validates it.
    pub dialect: String,
    /// Data bits on the serial line (8 unless the description says otherwise).
    pub data_bits: u8,
    /// Parity: `N`, `E` or `O`.
    pub parity: char,
    /// Stop bits.
    pub stop_bits: u8,
    /// Flow control: `none`, `xonxoff` or `rtscts`.
    pub flow: String,
}

// [@ANCHOR: radioctl_core_description_usb_protocol]
/// The USB protocol of a [`Family::UsbDevice`] rig.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UsbProtocol {
    /// Si570 synthesizer boards on the V-USB shared id (SoftRock AVR-USB, KTH PIC-USB, Peaberry, FA-SDR):
    /// vendor control requests with a frequency word in 11.21 fixed point.
    Si570,
    /// The same boards with DG8SAQ firmware older than 0x0F00: the Si570 divider registers are
    /// solved on the host and sent with request 0x30 (read with 0x3F).
    Si570Legacy,
    /// FiFi-SDR: the Si570 requests plus its own read and write requests.
    Fifisdr,
    /// AMSAT-UK FUNcube Dongle and Pro+: 64-byte HID reports.
    Funcube,
    /// Elektor SDR-USB: an FTDI chip in bit-bang mode.
    Elektor507,
    /// Digital World Traveller DRM receiver.
    Dwt,
    /// Microtelecom Perseus: the user's FX2 firmware and FPGA image are loaded when the board is
    /// opened (`radioctl_protocols::perseus`); the engine sends front-end operations to that
    /// session.
    Perseus,
}

impl UsbProtocol {
    const ALL: [UsbProtocol; 7] = [
        UsbProtocol::Si570,
        UsbProtocol::Si570Legacy,
        UsbProtocol::Fifisdr,
        UsbProtocol::Funcube,
        UsbProtocol::Elektor507,
        UsbProtocol::Dwt,
        UsbProtocol::Perseus,
    ];

    // [@ANCHOR: radioctl_core_usbprotocol_name]
    /// The name used in rig description files.
    pub fn name(self) -> &'static str {
        match self {
            UsbProtocol::Si570 => "si570",
            UsbProtocol::Si570Legacy => "si570-legacy",
            UsbProtocol::Fifisdr => "fifisdr",
            UsbProtocol::Funcube => "funcube",
            UsbProtocol::Elektor507 => "elektor507",
            UsbProtocol::Dwt => "dwt",
            UsbProtocol::Perseus => "perseus",
        }
    }

    // [@ANCHOR: radioctl_core_usbprotocol_from_name]
    /// The protocol with a file-format name.
    pub fn from_name(name: &str) -> Option<UsbProtocol> {
        UsbProtocol::ALL.into_iter().find(|p| p.name() == name)
    }
}

// [@ANCHOR: radioctl_core_description_usb_params]
/// Parameters of a [`Family::UsbDevice`] rig.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbParams {
    /// The device's protocol.
    pub protocol: UsbProtocol,
    /// USB vendor id.
    pub vendor_id: u16,
    /// USB product id.
    pub product_id: u16,
    /// The manufacturer string the device reports (V-USB boards share one id and are told apart by it); empty when none is used.
    pub manufacturer: String,
    /// The product string the device reports; empty when none is used.
    pub product: String,
    /// The Si570 frequency multiplier of the board (2 or 4), 0 for a device that has none.
    pub multiplier: u8,
}

// [@ANCHOR: radioctl_core_description_receiver_protocol]
/// Which protocol engine a [`Family::Receiver`] description uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiverProtocol {
    /// AOR ASCII commands (AR8000, AR8200, AR8600, AR5000, AR3000A, AR3030, AR2700, SR2200).
    Aor,
    /// Uniden and Bearcat scanners (BC245, BC250, BC780, BC895, BC898, BCD-396T, BCD-996T).
    Uniden,
    /// JRC receivers and transceivers (NRD-525, NRD-535, NRD-545, JST-145, JST-245).
    Jrc,
    /// Rohde and Schwarz (EB200, ESMC, EK895/6, XK852, XK2100).
    RohdeSchwarz,
    /// Icom PCR computer-controlled receivers (PCR100, PCR1000, PCR1500, PCR2500).
    IcomPcr,
    /// Icom marine transceivers (IC-M700PRO, IC-M710, IC-M802, IC-M803).
    IcomMarine,
}

impl ReceiverProtocol {
    // [@ANCHOR: radioctl_core_receiver_protocol_name]
    /// The name used in rig description files.
    pub fn name(self) -> &'static str {
        match self {
            ReceiverProtocol::Aor => "aor",
            ReceiverProtocol::Uniden => "uniden",
            ReceiverProtocol::Jrc => "jrc",
            ReceiverProtocol::RohdeSchwarz => "rohde-schwarz",
            ReceiverProtocol::IcomPcr => "icom-pcr",
            ReceiverProtocol::IcomMarine => "icom-marine",
        }
    }

    // [@ANCHOR: radioctl_core_receiver_protocol_from_name]
    /// The protocol with a file-format name.
    pub fn from_name(name: &str) -> Option<ReceiverProtocol> {
        [
            ReceiverProtocol::Aor,
            ReceiverProtocol::Uniden,
            ReceiverProtocol::Jrc,
            ReceiverProtocol::RohdeSchwarz,
            ReceiverProtocol::IcomPcr,
            ReceiverProtocol::IcomMarine,
        ]
        .into_iter()
        .find(|p| p.name() == name)
    }
}

// [@ANCHOR: radioctl_core_description_receiver_params]
/// Receiver-family parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiverParams {
    /// The protocol engine.
    pub protocol: ReceiverProtocol,
    /// The model's command set within the protocol (`ar8000`, `bc780`, ...); the engine's tables
    /// are keyed by it.
    pub dialect: String,
    /// The bus address (the Icom marine radios' and JRC's), when the protocol has one.
    pub address: Option<u8>,
    /// The default line speed in baud.
    pub baud: u32,
    /// Data bits on the serial line.
    pub data_bits: u8,
    /// Parity: `N`, `E` or `O`.
    pub parity: char,
    /// Stop bits.
    pub stop_bits: u8,
    /// Flow control: `none`, `xonxoff` or `rtscts`.
    pub flow: String,
}

// [@ANCHOR: radioctl_core_description_civ_params]
/// CI-V parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CivParams {
    /// The rig's CI-V address.
    pub address: u8,
    /// The controller's address (the software side), conventionally 0xE0.
    pub controller: u8,
    /// The byte the rig returns for the read-ID command.
    pub model_id: u8,
    /// True when the bus echoes every transmitted frame back (single-wire interface).
    pub echo: bool,
    /// Bytes of BCD in a frequency field: 5 (ten digits) for most models, 4 (eight digits, Hamlib's
    /// `civ_731_mode`: IC-735, IC-820H, IC-821H) and 6 for a model whose field is 5 bytes up to
    /// 5.85 GHz and 6 bytes above it (Hamlib's IC-905 rule). See [`CivParams::field_len`].
    pub frequency_bytes: u8,
    /// Which command set sets the frequency and the mode (see [`CivCommandSet`]).
    pub command_set: CivCommandSet,
    /// Which Main/Sub band commands (`07 D0`...) the model has (see [`CivMainSub`]).
    pub main_sub: CivMainSub,
    /// The wake-preamble table the model's CI-V guide prints for the power-on command (see
    /// [`CivWakeTable`]). Used only by a model with the `power-control` capability.
    pub wake_table: CivWakeTable,
    /// Where the guide says the power-on command is accepted (see [`CivPowerOnPort`]).
    pub power_on_port: CivPowerOnPort,
}

// [@ANCHOR: radioctl_core_description_civ_wake_table]
/// How many `FE` bytes the CI-V power-on command (`18 01`) must be preceded by, by line speed, as
/// the model's CI-V reference guide prints it. The count includes the two `FE` of the ordinary
/// preamble.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CivWakeTable {
    /// 4800 bps 7, 9600 bps 13, 19200 bps 25, 38400 bps 50, 57600 bps 75, 115200 bps 150
    /// (IC-7610 and IC-7300MK2 guides).
    #[default]
    Standard,
    /// 4800 bps 5, 9600 bps 9, 19200 bps 20, 38400 bps 40, 57600 bps 59, 115200 bps 119
    /// (IC-9700 guide).
    Compact,
}

// [@ANCHOR: radioctl_core_description_civ_power_on_port]
/// Which connector the model's guide says accepts the CI-V power-on command. The USB serial port
/// of most Icom radios is a bridge chip powered by the radio itself, so it may not exist while the
/// radio is off; the guides do not always say.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CivPowerOnPort {
    /// The guide names no connector. The command is sent on whichever port the rig is opened on;
    /// where the USB bridge is powered by the radio, the REMOTE jack may be needed (unverified).
    #[default]
    Unstated,
    /// Only the REMOTE (CI-V) jack, and only in remote standby (IC-7600, IC-7800, IC-7850/7851).
    RemoteJack,
    /// The USB port of the controller (IC-7760); not the REMOTE jack of its RF deck.
    UsbPort,
}

// [@ANCHOR: radioctl_core_description_civ_main_sub]
/// The Main/Sub band commands of a dual-receiver Icom (command `07`, sub commands `B0` to `D2`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CivMainSub {
    /// None: the model has one receiver or no documented form.
    #[default]
    None,
    /// `07 D0` selects the Main band and `07 D1` the Sub band; the book has no read of the
    /// selection and no dual watch command (IC-9100).
    Select,
    /// `Select` plus `07 D2` (read the selected band), no dual watch command (IC-9700, IC-7851:
    /// the IC-7851 book's C0/C1 notes contradict the other books, so dual watch is not claimed).
    SelectRead,
    /// `SelectRead` plus dual watch `07 C0` off, `07 C1` on, `07 C2` read (IC-7610, IC-7600,
    /// IC-7800, IC-7760).
    Full,
}

// [@ANCHOR: radioctl_core_description_civ_command_set]
/// The command numbers a CI-V model uses to set the frequency and to read and set the mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CivCommandSet {
    /// `05` sets the frequency, `04` reads the mode and `06` sets it (every model but one).
    #[default]
    Standard,
    /// The IC-F8101: `1A 35` sets the frequency, `1A 34` reads the mode and `1A 36` sets it, each
    /// with a two-byte mode field (`00`, code). The frequency is still read with `03`.
    F8101,
}

impl CivWakeTable {
    // [@ANCHOR: radioctl_core_civ_wake_table_fe_count]
    /// The number of `FE` bytes to send before `18 01` at `baud`. A speed between two table rows
    /// uses the next higher row (more `FE` bytes than needed are harmless); a speed above the
    /// last row scales the last row's count; a speed of 0 (not told) uses the last row.
    pub fn fe_count(self, baud: u32) -> usize {
        let rows: [(u32, usize); 6] = match self {
            CivWakeTable::Standard => [
                (4800, 7),
                (9600, 13),
                (19_200, 25),
                (38_400, 50),
                (57_600, 75),
                (115_200, 150),
            ],
            CivWakeTable::Compact => [
                (4800, 5),
                (9600, 9),
                (19_200, 20),
                (38_400, 40),
                (57_600, 59),
                (115_200, 119),
            ],
        };
        let (top_baud, top_count) = rows[5];
        if baud == 0 {
            return top_count;
        }
        if baud > top_baud {
            // Whole rows only: scale up and round up.
            return (top_count * baud as usize).div_ceil(top_baud as usize);
        }
        rows.iter()
            .find(|(b, _)| baud <= *b)
            .map_or(top_count, |(_, n)| *n)
    }
}

impl CivParams {
    // [@ANCHOR: radioctl_core_civparams_field_len]
    /// The number of BCD bytes the frequency field has for `hz` on this model.
    pub fn field_len(&self, hz: Hz) -> usize {
        match self.frequency_bytes {
            6 if hz.0 > 5_850_000_000 => 6,
            6 => 5,
            other => usize::from(other),
        }
    }
}

// [@ANCHOR: radioctl_core_description_kenwood_dialect]
/// Which command set a Kenwood-style rig speaks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum KenwoodDialect {
    /// The TS-2000 and TS-590 command set: `IF`, `MD`, `AG0nnn`.
    #[default]
    Classic,
    /// The TS-890S command set: no `IF`, the mode through `OM`, `AGnnn`, split through `TB`,
    /// one-digit `RA` and `PA`.
    Ts890,
    /// The older Kenwood set of the TS-440S (IC-10 manual) and its relatives: `IF` as the classic
    /// set, but `MD` only sets (the mode is read from `IF`), `FN` and `SP` replace `FR` and `FT`,
    /// `RU` and `RD` take no parameter, and there is no `SM`, `AG`, `RG`, `PC` or `KS`.
    Ts440,
    /// The TS-450S and TS-690S set (their external-control manual): as `Ts440` but split is set by
    /// `FR` and `FT` (set only) and `AI` has one digit.
    Ts450,
    /// The TS-990S set (its PC command reference): classic `IF`, `FA`, `RT`, `XT`, `RC`, `RU`/`RD`,
    /// `SM0`, `AI2`, but the mode is `OM0` (read) and `OM0<m>` (set), there is no `MD`, `FR`, `FT` or
    /// transmit state in `IF`, and the sub band is a second receiver and not a VFO B.
    Ts990,
    /// The R-5000 set (Hamlib's IC-10 backend, no Kenwood document read): the TS-440S set with an
    /// `IF` answer five characters shorter (30 characters between `IF` and `;`: the first
    /// offset field is absent), split by `FN` and `SP`.
    R5000,
    /// The TRC-80 set (Hamlib's `kenwood_get_freq_if`): the classic set, but the frequency is read
    /// from `IF` and not from `FA`.
    Trc80,
    /// The TS-870S set (its instruction manual, appendix D, PDF pp. 90-100): the classic `IF`, `FA`,
    /// `MD`, `FR`, `FT`, but `AG`, `RG`, `MG` take `nnn` with no leading `0`, the level ranges are
    /// the manual's (`KS` 001-100, `PC` 010-100, `ML` 000-255), `SM` is read as `SM;` and answered
    /// `SMnnnn`, and `RU` and `RD` take no parameter.
    Ts870,
    /// The TS-570D and TS-570S set (their instruction manual's appendix, PDF pp. 79-86): the
    /// TS-870S forms (`nnn` levels, `SM;`, parameterless `RU` and `RD`) with the TS-570's own
    /// ranges (`MG` 000-100, `KS` 010-060, `PC` 005-100) and no `ML`.
    Ts570,
}

impl KenwoodDialect {
    // [@ANCHOR: radioctl_core_kenwood_dialect_name]
    /// The name used in rig description files.
    pub fn name(self) -> &'static str {
        match self {
            KenwoodDialect::Classic => "classic",
            KenwoodDialect::Ts890 => "ts890",
            KenwoodDialect::Ts440 => "ts440",
            KenwoodDialect::Ts450 => "ts450",
            KenwoodDialect::Ts990 => "ts990",
            KenwoodDialect::R5000 => "r5000",
            KenwoodDialect::Trc80 => "trc80",
            KenwoodDialect::Ts870 => "ts870",
            KenwoodDialect::Ts570 => "ts570",
        }
    }

    // [@ANCHOR: radioctl_core_kenwood_dialect_from_name]
    /// The dialect with a file-format name.
    pub fn from_name(name: &str) -> Option<KenwoodDialect> {
        match name {
            "classic" => Some(KenwoodDialect::Classic),
            "ts890" => Some(KenwoodDialect::Ts890),
            "ts440" => Some(KenwoodDialect::Ts440),
            "ts450" => Some(KenwoodDialect::Ts450),
            "ts990" => Some(KenwoodDialect::Ts990),
            "r5000" => Some(KenwoodDialect::R5000),
            "trc80" => Some(KenwoodDialect::Trc80),
            "ts870" => Some(KenwoodDialect::Ts870),
            "ts570" => Some(KenwoodDialect::Ts570),
            _ => None,
        }
    }
}

// [@ANCHOR: radioctl_core_description_ky_form]
/// How a Kenwood model takes `KY` (send CW text), as its own manual documents it. The command is
/// used only where a manual of that model documents it (Bruce's decision of 2026-11-02): the
/// text field width, the characters and the stop differ per model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KyForm {
    /// No manual read documents `KY` for this model: send-CW-text is refused as not supported.
    Undocumented,
    /// `KY`, a space (P1) and a fixed field of `width` characters padded with spaces.
    Padded,
    /// `KY2` and up to `width` characters with no padding (TS-890S P1 = 2).
    Variable,
}

// [@ANCHOR: radioctl_core_description_ky_stop]
/// How a documented `KY` message is stopped in flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KyStop {
    /// No stop is documented for the model: send-CW-text is not offered for it, because a message
    /// that cannot be stopped is not allowed.
    None,
    /// `KY0;` (Set 2 of the TS-590, TS-890 and TS-990 guides).
    Ky0,
    /// `KY`, a space and a field of only spaces (TS-480 guide: all-space P2 stops the message).
    Blank,
}

// [@ANCHOR: radioctl_core_description_ky_params]
/// The `KY` capability of one Kenwood model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KyParams {
    /// The form of the command.
    pub form: KyForm,
    /// Characters in the text field (24 in every guide read).
    pub width: u8,
    /// Whether lower-case letters are in the guide's character table.
    pub lowercase: bool,
    /// Whether `@` is in the guide's character table.
    pub at_sign: bool,
    /// How a message in flight is stopped.
    pub stop: KyStop,
}

impl KyParams {
    /// A model whose manuals document no `KY`.
    pub const UNDOCUMENTED: KyParams = KyParams {
        form: KyForm::Undocumented,
        width: 0,
        lowercase: false,
        at_sign: false,
        stop: KyStop::None,
    };

    // [@ANCHOR: radioctl_core_ky_offers_send_cw]
    /// Whether the model gets the send-cw capability: documented and stoppable.
    pub fn offers_send_cw(&self) -> bool {
        self.form != KyForm::Undocumented && self.stop != KyStop::None
    }

    // [@ANCHOR: radioctl_core_ky_encode_text]
    /// The wire form of a message, or the reason it is refused: 1 to `width` characters of the
    /// guide's table with at least one that is not a space (an all-space field is a stop on some
    /// models), no `;`.
    pub fn encode_text(&self, text: &str) -> Result<String, String> {
        if !self.offers_send_cw() {
            return Err("send-CW-text (KY) is not documented for this model".into());
        }
        let width = usize::from(self.width);
        if text.is_empty() || text.len() > width {
            return Err(format!("CW text must be 1 to {width} characters"));
        }
        if text.trim().is_empty() {
            return Err("CW text must contain a character other than spaces".into());
        }
        let ok = |c: char| {
            c.is_ascii_uppercase()
                || c.is_ascii_digit()
                || (self.lowercase && c.is_ascii_lowercase())
                || (self.at_sign && c == '@')
                || " '\"()*+,-./:=?[_<#>]\\%".contains(c)
        };
        if let Some(bad) = text.chars().find(|c| !ok(*c)) {
            return Err(format!(
                "character {bad:?} is not in this model's CW character table"
            ));
        }
        Ok(match self.form {
            KyForm::Padded => format!("KY {text:<width$};"),
            _ => format!("KY2{text};"),
        })
    }

    // [@ANCHOR: radioctl_core_ky_encode_stop]
    /// The wire form of the stop, or `None` where none is documented.
    pub fn encode_stop(&self) -> Option<String> {
        match self.stop {
            KyStop::None => None,
            KyStop::Ky0 => Some("KY0;".to_string()),
            KyStop::Blank => Some(format!(
                "KY {:width$};",
                "",
                width = usize::from(self.width)
            )),
        }
    }
}

// [@ANCHOR: radioctl_core_description_kenwood_params]
/// Kenwood-style parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KenwoodParams {
    /// The number the rig returns for `ID;`.
    pub model_id: u16,
    /// The command set.
    pub dialect: KenwoodDialect,
    /// The model's `KY` (send CW text) record; `None` where the description does not record one.
    pub ky: Option<KyParams>,
    /// TS-890S only: the bandscope and filter scope come over the serial (COM/USB) link as split
    /// `DD2`/`DD3` frames (`scope_link = "serial"`) rather than as LAN `##DD2`/`##DD3` frames.
    pub scope_serial: bool,
}

// [@ANCHOR: radioctl_core_description_hh_dialect]
/// Which command set a Kenwood handheld or mobile speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HhDialect {
    /// TH-D7, TH-F6/F7, TH-G71, TM-D700, TM-V7: `FQ`, `MD`, `BC`, `TX`/`RX`.
    Th,
    /// TM-D710 and TM-V71: the fixed-width `FO` line (47 characters, mode in the last).
    Tm710,
    /// TH-D72: the `FO` line of 52 characters, the mode in the last.
    Th72,
    /// TH-D74: the `FO` line of 72 characters, the mode at column 31, `MD v,k` to set it.
    Th74,
}

impl HhDialect {
    // [@ANCHOR: radioctl_core_hh_dialect_name]
    /// The name used in rig description files.
    pub fn name(self) -> &'static str {
        match self {
            HhDialect::Th => "th",
            HhDialect::Tm710 => "tm710",
            HhDialect::Th72 => "th72",
            HhDialect::Th74 => "th74",
        }
    }

    // [@ANCHOR: radioctl_core_hh_dialect_from_name]
    /// The dialect with a file-format name.
    pub fn from_name(name: &str) -> Option<HhDialect> {
        match name {
            "th" => Some(HhDialect::Th),
            "tm710" => Some(HhDialect::Tm710),
            "th72" => Some(HhDialect::Th72),
            "th74" => Some(HhDialect::Th74),
            _ => None,
        }
    }
}

// [@ANCHOR: radioctl_core_description_kenwood_hh_params]
/// Kenwood handheld and mobile parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KenwoodHhParams {
    /// The command set.
    pub dialect: HhDialect,
}

// [@ANCHOR: radioctl_core_description_elecraft_params]
/// Elecraft-style parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElecraftParams {
    /// The number the rig returns for `ID;` (017 on the K3, KX3 and KX2).
    pub model_id: u16,
    /// Per-model wire ranges `(level, min, max)` that replace the K3 ranges of the engine's
    /// `level_wire` (the KX3's `AG` is 0-60, `RG` 190-250, `MG` 0-80 and `PC` 0-15). Empty means
    /// the K3 ranges apply.
    pub level_ranges: Vec<(Level, u16, u16)>,
    /// The K4: no `RO`, the RIT/XIT offset is set with `RC;` then `RU`/`RD` and read from `IF`.
    pub k4: bool,
}

impl ElecraftParams {
    /// Parameters with a model id and no per-model level ranges.
    pub fn new(model_id: u16) -> ElecraftParams {
        ElecraftParams {
            model_id,
            level_ranges: Vec::new(),
            k4: false,
        }
    }

    // [@ANCHOR: radioctl_core_elecraft_level_range]
    /// The per-model `(min, max)` of `level`, if the description gives one.
    pub fn level_range(&self, level: Level) -> Option<(u16, u16)> {
        self.level_ranges
            .iter()
            .find(|(l, _, _)| *l == level)
            .map(|(_, min, max)| (*min, *max))
    }
}

// [@ANCHOR: radioctl_core_description_scope_params]
/// Spectrum scope (band scope) parameters of a model, for waveform data the rig sends on its own
/// (Icom CI-V command 0x27).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeParams {
    /// Independent scopes (receivers): 1, or 2 on a Main/Sub rig.
    pub receivers: u8,
    /// Amplitude samples in one complete sweep ("line").
    pub line_length: u16,
    /// Amplitude samples carried by one waveform frame.
    pub samples_per_frame: u16,
    /// Largest amplitude sample the rig sends (0 is the bottom of the display).
    pub amplitude_max: u16,
    /// The span choices in hertz (full width, as the rig's menu shows them).
    pub spans_hz: Vec<u64>,
}

// [@ANCHOR: radioctl_core_description_power_meter_params]
/// The calibration points of a rig's raw power meter: `(raw, milliwatts)`, ascending in both.
/// A rig that reports only a relative bar has none, and radioctl then reports a relative value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PowerMeterParams {
    /// Ascending `(raw reading, milliwatts)` points; used when no band below matches, or the
    /// frequency is unknown. For a multi-band rig it is the highest rating, which over-states
    /// the watts elsewhere (errs toward tripping), never under-states.
    pub points: Vec<(u16, u32)>,
    /// Per-band points for a rig whose rated output differs by band: ascending `max_hz`, the first
    /// band whose `max_hz` is at or above the transmit frequency applies.
    pub bands: Vec<PowerBand>,
}

// [@ANCHOR: radioctl_core_description_power_band]
/// The power meter points of one band, up to and including `max_hz`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PowerBand {
    /// Highest frequency in hertz this band covers.
    pub max_hz: u64,
    /// Ascending `(raw reading, milliwatts)` points.
    pub points: Vec<(u16, u32)>,
}

impl PowerMeterParams {
    // [@ANCHOR: radioctl_core_powermeter_cal]
    /// The calibration, `None` when the points do not form one.
    pub fn cal(&self) -> Option<crate::power::PowerCal> {
        points_cal(&self.points)
    }

    // [@ANCHOR: radioctl_core_powermeter_cal_at]
    /// The calibration for a transmit frequency: the matching band's, else [`Self::cal`] (also
    /// when the frequency is unknown).
    pub fn cal_at(&self, hz: Option<u64>) -> Option<crate::power::PowerCal> {
        hz.and_then(|hz| self.bands.iter().find(|b| hz <= b.max_hz))
            .map_or_else(|| self.cal(), |b| points_cal(&b.points))
    }
}

// [@ANCHOR: radioctl_core_description_points_cal]
/// A calibration from `(raw, milliwatts)` points; `None` when they do not form one.
pub fn points_cal(points: &[(u16, u32)]) -> Option<crate::power::PowerCal> {
    crate::power::PowerCal::new(
        points
            .iter()
            .map(|(raw, mw)| (f64::from(*raw), f64::from(*mw) / 1000.0))
            .collect(),
    )
}

// [@ANCHOR: radioctl_core_description_level_params]
/// The receive attenuator and preamplifier steps a model has. Empty and zero mean the model has
/// neither, or radioctl knows no command for them: the engines then refuse the levels.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LevelParams {
    /// The attenuation in decibels of each attenuator step, ascending; step `n` (1-based) is the
    /// `n`th entry and step 0 is off. A one-entry list is an attenuator that is simply on or off.
    pub attenuator_db: Vec<u8>,
    /// For a step attenuator that takes any whole number of decibels from 0 up to this (an
    /// OpenHPSDR radio's 0 to 31 dB), the largest; 0 when `attenuator_db` lists the steps.
    pub attenuator_any_up_to_db: u8,
    /// How many preamplifier steps above off the model has (0 for none).
    pub preamp_steps: u8,
    /// How many antenna connectors the rig itself selects between (0 for none, or no known command).
    pub antenna_ports: u8,
    /// Levels (of the plain `14` family: AF, RF, microphone, monitor, keyer, power) the model's
    /// command table does not have; the CI-V engine and virtual rig refuse them. Empty means the
    /// model has them all, which is what a description without `levels.absent` states.
    pub absent: Vec<Level>,
    /// The model sets and reports its squelch threshold.
    pub squelch: bool,
    /// The model sets and reports a fast, mid or slow AGC.
    pub agc: bool,
}

impl LevelParams {
    // [@ANCHOR: radioctl_core_levelparams_lacks]
    /// True when the description lists `level` as absent from the model.
    pub fn lacks(&self, level: Level) -> bool {
        self.absent.contains(&level)
    }

    // [@ANCHOR: radioctl_core_levelparams_max_attenuation]
    /// The largest attenuation in decibels, `None` when the model has no attenuator.
    pub fn max_attenuation_db(&self) -> Option<u8> {
        if self.attenuator_any_up_to_db > 0 {
            Some(self.attenuator_any_up_to_db)
        } else {
            self.attenuator_db.last().copied()
        }
    }

    // [@ANCHOR: radioctl_core_levelparams_attenuator_step]
    /// The 1-based step whose attenuation is `db`, or 0 for `db == 0` (off); `None` if no step has
    /// that attenuation.
    pub fn attenuator_step(&self, db: u16) -> Option<u8> {
        if db == 0 {
            return Some(0);
        }
        if self.attenuator_any_up_to_db > 0 {
            return u8::try_from(db)
                .ok()
                .filter(|d| *d <= self.attenuator_any_up_to_db);
        }
        let index = self
            .attenuator_db
            .iter()
            .position(|d| u16::from(*d) == db)?;
        u8::try_from(index + 1).ok()
    }

    // [@ANCHOR: radioctl_core_levelparams_attenuator_db]
    /// The attenuation in decibels of 1-based step `step` (0 is off, 0 dB); `None` for a step the
    /// model does not have.
    pub fn attenuator_db_of(&self, step: u8) -> Option<u16> {
        if step == 0 {
            return Some(0);
        }
        if self.attenuator_any_up_to_db > 0 {
            return (step <= self.attenuator_any_up_to_db).then_some(u16::from(step));
        }
        usize::from(step)
            .checked_sub(1)
            .and_then(|index| self.attenuator_db.get(index))
            .map(|d| u16::from(*d))
    }
}

// [@ANCHOR: radioctl_core_description_yaesu_params]
/// Yaesu newcat parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YaesuParams {
    /// The number the rig returns for `ID;` (`ID0670;` is 670).
    pub model_id: u16,
    /// Digits of the `FA`/`FB` frequency and of the `IF` VFO-A frequency: 9 on the FT-991A,
    /// FT-891, FT-710, FTDX10 and FTDX101, 8 on the FT-450, FT-950, FT-2000, FTDX1200,
    /// FTDX3000, FTDX5000 and FTDX9000.
    pub frequency_digits: u8,
    /// Per-model wire ranges `(level, min, max)` that replace the engine's defaults (the FT-891's
    /// `RG` is 0-30, the FTDX5000's `MG` and `PC` are 0-255). Empty means the defaults apply.
    pub level_ranges: Vec<(Level, u16, u16)>,
    /// How the clarifier is switched: by `RT`/`XT` (the default), or by `CF` on the FT-891.
    pub clarifier: YaesuClarifier,
    /// True when split is the `ST` command (FT-891, FT-710, FTDX10, FTDX101: `ST1;` is on) instead
    /// of `FT2;`/`FT3;` (FT-991A and the models where `FT` picks the transmit VFO).
    pub split_st: bool,
    /// True when `FT` picks the transmitting band, Main or Sub (`FT2;` Main, `FT3;` Sub; the read
    /// answers `FT0;` or `FT1;`) instead of the VFO: FTDX5000 and FTDX9000. Read and set through
    /// `Op::GetTxReceiver` and `Op::SetTxReceiver`.
    pub tx_band: bool,
}

// [@ANCHOR: radioctl_core_description_yaesu_clarifier]
/// The command that switches the clarifier on a Yaesu newcat model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum YaesuClarifier {
    /// `RT` (receive) and `XT` (transmit), with `RC`/`RU`/`RD` for the offset: FT-991A and most others.
    #[default]
    RtXt,
    /// `CF P1 P2 P3` (P2 0 off, 1 on): the receive clarifier only, there is no transmit clarifier command; the offset is
    /// still `RC`/`RU`/`RD`. FT-891.
    CfReceive,
    /// `CF P1 P2 P3 P4 P5 P6 P7 P8`: one command switches the receive (P4) and transmit (P5) clarifiers
    /// together (P3 0) and sets the offset (P3 1, a sign and four digits); there is no `RT`, `XT`, `RC`,
    /// `RU` or `RD`. FT-710.
    CfRxTx,
    /// `RT` (receive only) with `RC`/`RU`/`RD` for the offset, and no `XT`: the book has no transmit
    /// clarifier command. FT-450 and FT-450D.
    RtReceive,
}

impl YaesuParams {
    // [@ANCHOR: radioctl_core_yaesu_level_range]
    /// The per-model `(min, max)` of `level`, if the description gives one.
    pub fn level_range(&self, level: Level) -> Option<(u16, u16)> {
        self.level_ranges
            .iter()
            .find(|(l, _, _)| *l == level)
            .map(|(_, min, max)| (*min, *max))
    }
}

// [@ANCHOR: radioctl_core_description_yaesu_legacy_params]
/// Yaesu legacy five-byte CAT parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YaesuLegacyParams {
    /// Stop bits on the CAT serial line (2 on the FT-817, FT-857 and FT-897).
    pub stop_bits: u8,
    /// True when a frequency from 1.2 to 1.3 GHz is sent as its seven low digits with the nibble C ahead
    /// (the FT-736R's 1.2 GHz module, as Hamlib's `ft736_set_freq` does); false for every other model.
    pub high_band_flag: bool,
    /// The block-protocol commands and status reads of the later models (FT-747 to FT-1000MP and
    /// the receivers), or `None` for the FT-817 family, whose commands the engine knows itself.
    pub block: Option<LegacyBlock>,
}

// [@ANCHOR: radioctl_core_description_legacy_freq_form]
/// How a frequency is written into five-byte-block bytes (a command's parameters or a field of a
/// status record).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegacyFreqForm {
    /// Eight BCD digits in four bytes, most significant first, 10 Hz units (FT-817 family,
    /// FT-767GX status, FRG-9600 set).
    Bcd10HzMsb,
    /// Eight BCD digits in four bytes, least significant byte first, 10 Hz units (the set-frequency
    /// parameters of FT-747 to FT-1000MP and the FT-757GXII status).
    Bcd10HzLsb,
    /// Eight BCD digits in four bytes, most significant first, 1 Hz units (FT-747 status; the radio
    /// resolves 25 Hz).
    Bcd1HzMsb,
    /// Binary, three bytes, most significant first, 10 Hz units (FT-840, 890, 900, 990, 1000).
    Bin10HzMsb3,
    /// Binary, three bytes, least significant first, 10 Hz units (FRG-100).
    Bin10HzLsb3,
    /// Binary, four bytes, most significant first, 10 Hz units (VR-5000 set).
    Bin10HzMsb4,
    /// Binary, four bytes, most significant first, 1 Hz units (FT-920 status, as Hamlib reads it).
    Bin1HzMsb4,
    /// Binary, four bytes, most significant first, 1.25 Hz units (FT-100 status).
    Bin125Msb4,
    /// Binary, four bytes, most significant first, 0.625 Hz units (FT-1000MP status, as Hamlib reads it).
    Bin0625Msb4,
    /// The FRG-8800 form: BCD digits least significant first from the 100 Hz digit, the low nibble
    /// of the first byte a one-hot code of the 25 Hz step. Writes only.
    Frg8800,
}

impl LegacyFreqForm {
    // [@ANCHOR: radioctl_core_legacy_form_width]
    /// Bytes a frequency in this form occupies.
    pub fn width(self) -> usize {
        match self {
            LegacyFreqForm::Bin10HzMsb3 | LegacyFreqForm::Bin10HzLsb3 => 3,
            _ => 4,
        }
    }

    // [@ANCHOR: radioctl_core_legacy_form_unit]
    /// Hertz per count for the binary and BCD forms, in thousandths of a hertz.
    fn unit_millihz(self) -> u64 {
        match self {
            LegacyFreqForm::Bcd1HzMsb | LegacyFreqForm::Bin1HzMsb4 => 1_000,
            LegacyFreqForm::Bin125Msb4 => 1_250,
            LegacyFreqForm::Bin0625Msb4 => 625,
            _ => 10_000,
        }
    }

    fn is_bcd(self) -> bool {
        matches!(
            self,
            LegacyFreqForm::Bcd10HzMsb | LegacyFreqForm::Bcd10HzLsb | LegacyFreqForm::Bcd1HzMsb
        )
    }

    fn lsb_first(self) -> bool {
        matches!(
            self,
            LegacyFreqForm::Bcd10HzLsb | LegacyFreqForm::Bin10HzLsb3 | LegacyFreqForm::Frg8800
        )
    }

    // [@ANCHOR: radioctl_core_legacy_form_encode]
    /// The bytes for a frequency, or `None` when it is not a whole count of this form's unit or
    /// does not fit the width.
    pub fn encode(self, hz: Hz) -> Option<Vec<u8>> {
        if self == LegacyFreqForm::Frg8800 {
            // The BCD digits of the 10 Hz count, least significant byte first; the first byte keeps
            // the 100 Hz digit in its high nibble and a one-hot code of the 25 Hz step in the low.
            if !hz.0.is_multiple_of(25) || hz.0 > 999_999_975 {
                return None;
            }
            let mut rest = hz.0 / 10;
            let mut out = vec![0u8; 4];
            for byte in out.iter_mut() {
                let pair = (rest % 100) as u8;
                *byte = ((pair / 10) << 4) | (pair % 10);
                rest /= 100;
            }
            out[0] = (out[0] & 0xF0) | (1 << ((hz.0 % 100) / 25));
            return Some(out);
        }
        let millihz = hz.0.checked_mul(1_000)?;
        let unit = self.unit_millihz();
        if !millihz.is_multiple_of(unit) {
            return None;
        }
        let count = millihz / unit;
        let width = self.width();
        let mut bytes = vec![0u8; width];
        if self.is_bcd() {
            let mut rest = count;
            for byte in bytes.iter_mut().rev() {
                let pair = (rest % 100) as u8;
                *byte = ((pair / 10) << 4) | (pair % 10);
                rest /= 100;
            }
            if rest != 0 {
                return None;
            }
        } else {
            if count >> (8 * width) != 0 {
                return None;
            }
            for (i, byte) in bytes.iter_mut().rev().enumerate() {
                *byte = (count >> (8 * i)) as u8;
            }
        }
        if self.lsb_first() {
            bytes.reverse();
        }
        Some(bytes)
    }

    // [@ANCHOR: radioctl_core_legacy_form_decode]
    /// The frequency in hertz from the bytes (as many as [`LegacyFreqForm::width`]), or `None` on a
    /// non-digit BCD nibble, a bad step code or a wrong-length slice.
    pub fn decode(self, bytes: &[u8]) -> Option<Hz> {
        if bytes.len() != self.width() {
            return None;
        }
        if self == LegacyFreqForm::Frg8800 {
            let pair = |b: u8| {
                (b >> 4 <= 9 && b & 15 <= 9).then(|| u64::from(b >> 4) * 10 + u64::from(b & 15))
            };
            let step = match bytes[0] & 15 {
                1 => 0,
                2 => 25,
                4 => 50,
                8 => 75,
                _ => return None,
            };
            return Some(Hz(u64::from(bytes[0] >> 4) * 100
                + step
                + pair(bytes[1])? * 1_000
                + pair(bytes[2])? * 100_000
                + pair(bytes[3])? * 10_000_000));
        }
        let mut ordered = bytes.to_vec();
        if self.lsb_first() {
            ordered.reverse();
        }
        let mut count: u64 = 0;
        for byte in &ordered {
            if self.is_bcd() {
                let (high, low) = (byte >> 4, byte & 15);
                if high > 9 || low > 9 {
                    return None;
                }
                count = count * 100 + u64::from(high * 10 + low);
            } else {
                count = count * 256 + u64::from(*byte);
            }
        }
        // Whole hertz only: the 1.25 Hz and 0.625 Hz forms round down.
        Some(Hz(count * self.unit_millihz() / 1_000))
    }
}

// [@ANCHOR: radioctl_core_description_legacy_command]
/// A five-byte command with a slot for a parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyCommand {
    /// The block as sent, the slot bytes zero (or whatever a fixed byte there should be).
    pub template: [u8; 5],
    /// Index in the block of the first slot byte (the mode code, or the first frequency byte).
    pub at: u8,
    /// How a frequency fills the slot, for the set-frequency command.
    pub form: Option<LegacyFreqForm>,
}

// [@ANCHOR: radioctl_core_description_legacy_flag]
/// A flag in a status record: a byte offset, a mask, and whether the feature is on when a bit of the mask is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LegacyFlag {
    /// Byte offset in the reply.
    pub offset: u16,
    /// Bits of the byte that matter.
    pub mask: u8,
    /// True when the feature is on if any masked bit is set; false when it is on if they are all clear.
    pub on_when_set: bool,
}

// [@ANCHOR: radioctl_core_description_legacy_read]
/// One status read: the request, the reply length and where the fields are in the reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyRead {
    /// The five request bytes.
    pub request: [u8; 5],
    /// Reply length in bytes.
    pub length: u16,
    /// Offset and form of the frequency, if the reply has it.
    pub frequency: Option<(u16, LegacyFreqForm)>,
    /// Offset and mask of the mode byte, if the reply has it.
    pub mode: Option<(u16, u8)>,
    /// PTT flag.
    pub ptt: Option<LegacyFlag>,
    /// Split flag.
    pub split: Option<LegacyFlag>,
    /// "A VFO, not a memory, is displayed" flag, with VFO A the one active. radioctl never reads
    /// it; a controller that does (Hamlib's FT-840, FT-890 and FT-900 backends read it at open and
    /// refuse to set a mode or read a frequency when neither it nor a memory flag is set) needs a
    /// virtual rig to set it.
    pub vfo_mode: Option<LegacyFlag>,
}

// [@ANCHOR: radioctl_core_description_legacy_block]
/// The commands and status reads of a block-protocol Yaesu legacy model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyBlock {
    /// Set the frequency.
    pub set_frequency: Option<LegacyCommand>,
    /// Set the mode; the slot is one byte of the description's mode code.
    pub set_mode: Option<LegacyCommand>,
    /// PTT on and PTT off blocks.
    pub ptt: Option<([u8; 5], [u8; 5])>,
    /// Split on and split off blocks.
    pub split: Option<([u8; 5], [u8; 5])>,
    /// Status reads.
    pub reads: Vec<LegacyRead>,
    /// Mode codes as the status reads return them (they differ from the set codes on most models).
    pub status_modes: Vec<(u8, Mode)>,
    /// True when the radio echoes each command block (FT-767GX) and the engine expects the echo.
    pub echo: bool,
}

// [@ANCHOR: radioctl_core_description_flex_params]
/// FlexRadio SmartSDR parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlexParams {
    /// The model name the radio reports in `info` and in discovery (`FLEX-6300`).
    pub model: String,
    /// Spectrum capture units (receiver front ends): 1, or 2 on the FLEX-6700.
    pub scus: u8,
    /// The slice receiver (0 is slice A) the description's VFO A is; the SmartSDR slice A to H
    /// models of Hamlib are slices 0 to 7.
    pub slice: u8,
}

// [@ANCHOR: radioctl_core_description_hpsdr_params]
/// OpenHPSDR network radio parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HpsdrParams {
    /// Model name (`ANAN-100`).
    pub model: String,
    /// Wire protocol, 1 or 2.
    pub protocol: u8,
    /// True for the ANAN-10 power calibration constant, false for the ANAN-100.
    pub anan10: bool,
}

// [@ANCHOR: radioctl_core_description_timing]
/// Command timing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    /// How long to wait for a reply.
    pub timeout: Duration,
    /// How many times the actor repeats a command that timed out.
    pub retries: u8,
    /// Minimum gap between commands.
    pub inter_command: Duration,
}

// [@ANCHOR: radioctl_core_description_rig_description]
/// Everything radioctl knows about one model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RigDescription {
    /// A stable identifier, e.g. `icom-ic-7300`.
    pub id: String,
    /// A display name.
    pub name: String,
    /// The protocol family.
    pub family: Family,
    /// CI-V parameters, present for [`Family::IcomCiv`].
    pub civ: Option<CivParams>,
    /// Kenwood parameters, present for [`Family::KenwoodAscii`].
    pub kenwood: Option<KenwoodParams>,
    /// Elecraft parameters, present for [`Family::ElecraftAscii`].
    pub elecraft: Option<ElecraftParams>,
    /// Yaesu newcat parameters, present for [`Family::YaesuNewcat`].
    pub yaesu: Option<YaesuParams>,
    /// Yaesu legacy parameters, present for [`Family::YaesuLegacy`].
    pub yaesu_legacy: Option<YaesuLegacyParams>,
    /// Kenwood handheld and mobile parameters, present for [`Family::KenwoodHh`].
    pub kenwood_hh: Option<KenwoodHhParams>,
    /// FlexRadio parameters, present for [`Family::Flex`].
    pub flex: Option<FlexParams>,
    /// OpenHPSDR parameters, present for [`Family::Hpsdr`].
    pub hpsdr: Option<HpsdrParams>,
    /// Vendor serial parameters, present for [`Family::SerialVendor`].
    pub vendor: Option<VendorParams>,
    /// Receiver parameters, present for [`Family::Receiver`].
    pub receiver: Option<ReceiverParams>,
    /// USB device parameters, present for [`Family::UsbDevice`].
    pub usb: Option<UsbParams>,
    /// Spectrum scope parameters, for the models that have a scope over CAT.
    pub scope: Option<ScopeParams>,
    /// Attenuator and preamplifier steps.
    pub levels: LevelParams,
    /// The calibration of the rig's raw power meter, when a source gives one.
    pub power_meter: Option<PowerMeterParams>,
    /// What the rig can do.
    pub capabilities: CapabilitySet,
    /// Mode to wire code: a CI-V mode byte, or the ASCII byte of a Kenwood `MD` digit.
    pub mode_codes: Vec<(Mode, u8)>,
    /// Command timing.
    pub timing: Timing,
    /// Frequency a virtual rig of this model starts at.
    pub default_frequency: Hz,
    /// Mode a virtual rig of this model starts in.
    pub default_mode: Mode,
    /// The `(min, max)` frequency the rig can be set to, from the rig file's `[frequency]`
    /// section. `None` means the model's range is not known: [`RigDescription::frequency_limits`]
    /// then gives the generous default.
    pub frequency_range: Option<(Hz, Hz)>,
}

/// The highest frequency accepted for a model whose range is not stated: 50 GHz, above every
/// band of every shipped rig. The lowest is 0 Hz.
pub const DEFAULT_MAX_FREQUENCY: Hz = Hz(50_000_000_000);

impl RigDescription {
    // [@ANCHOR: radioctl_core_description_frequency_limits]
    /// The `(min, max)` frequency `SetFrequency` accepts, both inclusive: the model's own range,
    /// or 0 Hz to [`DEFAULT_MAX_FREQUENCY`] when the rig file states none.
    pub fn frequency_limits(&self) -> (Hz, Hz) {
        self.frequency_range
            .unwrap_or((Hz(0), DEFAULT_MAX_FREQUENCY))
    }

    // [@ANCHOR: radioctl_core_description_mode_code]
    /// The wire code for a mode, if the model has one.
    pub fn mode_code(&self, mode: Mode) -> Option<u8> {
        self.mode_codes
            .iter()
            .find(|(m, _)| *m == mode)
            .map(|(_, code)| *code)
    }

    // [@ANCHOR: radioctl_core_description_code_mode]
    /// The mode for a wire code, if the model has one.
    pub fn code_mode(&self, code: u8) -> Option<Mode> {
        self.mode_codes
            .iter()
            .find(|(_, c)| *c == code)
            .map(|(mode, _)| *mode)
    }

    // [@ANCHOR: radioctl_core_description_ic7300]
    /// An Icom IC-7300 style CI-V description (address 0x94). Unverified; see the module note.
    pub fn ic7300() -> RigDescription {
        RigDescription {
            id: "icom-ic-7300".into(),
            name: "Icom IC-7300".into(),
            family: Family::IcomCiv,
            civ: Some(CivParams {
                address: 0x94,
                controller: 0xE0,
                model_id: 0x94,
                echo: false,
                frequency_bytes: 5,
                command_set: CivCommandSet::Standard,
                main_sub: CivMainSub::None,
                wake_table: CivWakeTable::Standard,
                power_on_port: CivPowerOnPort::Unstated,
            }),
            kenwood: None,
            elecraft: None,
            yaesu: None,
            yaesu_legacy: None,
            kenwood_hh: None,
            flex: None,
            hpsdr: None,
            vendor: None,
            usb: None,
            receiver: None,
            scope: None,
            levels: LevelParams::default(),
            power_meter: None,
            capabilities: CapabilitySet::of(&[
                Capability::ReadFrequency,
                Capability::SetFrequency,
                Capability::ReadMode,
                Capability::SetMode,
                Capability::ReadPtt,
                Capability::SetPtt,
                Capability::ReadSignal,
                Capability::ReadPower,
                Capability::SendCw,
                Capability::Transceive,
            ]),
            mode_codes: vec![
                (Mode::Lsb, 0x00),
                (Mode::Usb, 0x01),
                (Mode::Am, 0x02),
                (Mode::Cw, 0x03),
                (Mode::Rtty, 0x04),
                (Mode::Fm, 0x05),
                (Mode::Wfm, 0x06),
                (Mode::CwR, 0x07),
                (Mode::RttyR, 0x08),
            ],
            timing: Timing {
                timeout: Duration::from_millis(1000),
                retries: 3,
                inter_command: Duration::ZERO,
            },
            default_frequency: Hz(14_074_000),
            default_mode: Mode::Usb,
            frequency_range: None,
        }
    }

    // [@ANCHOR: radioctl_core_description_ts2000]
    /// A Kenwood TS-2000 style ASCII description. Unverified; see the module note.
    pub fn ts2000() -> RigDescription {
        RigDescription {
            id: "kenwood-ts-2000".into(),
            name: "Kenwood TS-2000".into(),
            family: Family::KenwoodAscii,
            civ: None,
            kenwood: Some(KenwoodParams {
                model_id: 19,
                dialect: KenwoodDialect::Classic,
                ky: None,
                scope_serial: false,
            }),
            elecraft: None,
            yaesu: None,
            yaesu_legacy: None,
            kenwood_hh: None,
            flex: None,
            hpsdr: None,
            vendor: None,
            usb: None,
            receiver: None,
            scope: None,
            levels: LevelParams::default(),
            power_meter: None,
            capabilities: CapabilitySet::of(&[
                Capability::ReadFrequency,
                Capability::SetFrequency,
                Capability::SecondVfo,
                Capability::ReadMode,
                Capability::SetMode,
                Capability::SetPtt,
                Capability::ReadSignal,
                Capability::Transceive,
            ]),
            mode_codes: vec![
                (Mode::Lsb, b'1'),
                (Mode::Usb, b'2'),
                (Mode::Cw, b'3'),
                (Mode::Fm, b'4'),
                (Mode::Am, b'5'),
                (Mode::Rtty, b'6'),
                (Mode::CwR, b'7'),
                (Mode::RttyR, b'9'),
            ],
            timing: Timing {
                timeout: Duration::from_millis(200),
                retries: 3,
                inter_command: Duration::ZERO,
            },
            default_frequency: Hz(14_074_000),
            default_mode: Mode::Usb,
            frequency_range: None,
        }
    }
}

#[cfg(test)]
mod tests {
    // Tests [@ANCHOR: radioctl_core_hh_dialect_name]
    // Tests [@ANCHOR: radioctl_core_hh_dialect_from_name]
    // Tests [@ANCHOR: radioctl_core_description_hh_dialect]
    #[test]
    fn handheld_dialect_names_round_trip() {
        for d in [
            HhDialect::Th,
            HhDialect::Tm710,
            HhDialect::Th72,
            HhDialect::Th74,
        ] {
            assert_eq!(HhDialect::from_name(d.name()), Some(d));
        }
        assert_eq!(HhDialect::from_name("nope"), None);
    }

    use super::*;

    // Tests [@ANCHOR: radioctl_core_description_mode_code]
    // Tests [@ANCHOR: radioctl_core_description_code_mode]
    // Tests [@ANCHOR: radioctl_core_description_rig_description]
    #[test]
    fn mode_tables_round_trip() {
        for desc in [RigDescription::ic7300(), RigDescription::ts2000()] {
            for (mode, code) in desc.mode_codes.clone() {
                assert_eq!(desc.mode_code(mode), Some(code));
                assert_eq!(desc.code_mode(code), Some(mode));
            }
        }
        assert_eq!(RigDescription::ic7300().mode_code(Mode::Usb), Some(0x01));
        assert_eq!(RigDescription::ts2000().mode_code(Mode::Usb), Some(b'2'));
        assert_eq!(RigDescription::ts2000().code_mode(b'8'), None);
    }

    // Tests [@ANCHOR: radioctl_core_usbprotocol_name]
    // Tests [@ANCHOR: radioctl_core_usbprotocol_from_name]
    // Tests [@ANCHOR: radioctl_core_description_usb_params]
    // Tests [@ANCHOR: radioctl_core_description_usb_protocol]
    // Tests [@ANCHOR: radioctl_core_rigfile_usb_section]
    #[test]
    fn usb_protocol_names_round_trip() {
        for p in UsbProtocol::ALL {
            assert_eq!(UsbProtocol::from_name(p.name()), Some(p));
        }
        assert_eq!(UsbProtocol::from_name("nope"), None);
    }

    // Tests [@ANCHOR: radioctl_core_vendorprotocol_from_name]
    // Tests [@ANCHOR: radioctl_core_vendorprotocol_name]
    // Tests [@ANCHOR: radioctl_core_description_vendor_params]
    // Tests [@ANCHOR: radioctl_core_description_vendor_protocol]
    // Tests [@ANCHOR: radioctl_core_rigfile_vendor_section]
    #[test]
    fn vendor_protocol_names_round_trip() {
        assert_eq!(
            VendorProtocol::from_name("tentec"),
            Some(VendorProtocol::Tentec)
        );
        assert_eq!(VendorProtocol::Tentec.name(), "tentec");
        assert_eq!(
            VendorProtocol::from_name("drake"),
            Some(VendorProtocol::Drake)
        );
        assert_eq!(VendorProtocol::Drake.name(), "drake");
        assert_eq!(
            VendorProtocol::from_name("alinco"),
            Some(VendorProtocol::Alinco)
        );
        assert_eq!(VendorProtocol::Alinco.name(), "alinco");
        assert_eq!(
            VendorProtocol::from_name("racal"),
            Some(VendorProtocol::Racal)
        );
        assert_eq!(VendorProtocol::Racal.name(), "racal");
        for p in [
            VendorProtocol::Commradio,
            VendorProtocol::Adat,
            VendorProtocol::Gomspace,
            VendorProtocol::Rshfiq,
            VendorProtocol::Rft,
            VendorProtocol::Drt1,
            VendorProtocol::Prm80,
        ] {
            assert_eq!(VendorProtocol::from_name(p.name()), Some(p));
        }
        assert_eq!(
            VendorProtocol::from_name("skanti"),
            Some(VendorProtocol::Skanti)
        );
        assert_eq!(VendorProtocol::Skanti.name(), "skanti");
        assert_eq!(
            VendorProtocol::from_name("barrett"),
            Some(VendorProtocol::Barrett)
        );
        assert_eq!(VendorProtocol::Barrett.name(), "barrett");
        assert_eq!(
            VendorProtocol::from_name("codan"),
            Some(VendorProtocol::Codan)
        );
        assert_eq!(VendorProtocol::Codan.name(), "codan");
        assert_eq!(
            VendorProtocol::from_name("kachina"),
            Some(VendorProtocol::Kachina)
        );
        assert_eq!(VendorProtocol::Kachina.name(), "kachina");
        assert_eq!(
            VendorProtocol::from_name("lowe"),
            Some(VendorProtocol::Lowe)
        );
        assert_eq!(VendorProtocol::Lowe.name(), "lowe");
        assert_eq!(
            VendorProtocol::from_name("guohe"),
            Some(VendorProtocol::Guohe)
        );
        assert_eq!(VendorProtocol::Guohe.name(), "guohe");
        assert_eq!(
            VendorProtocol::from_name("dorji"),
            Some(VendorProtocol::Dorji)
        );
        assert_eq!(VendorProtocol::Dorji.name(), "dorji");
        assert_eq!(VendorProtocol::from_name("mds"), Some(VendorProtocol::Mds));
        assert_eq!(VendorProtocol::Mds.name(), "mds");
        assert_eq!(VendorProtocol::from_name("xg3"), Some(VendorProtocol::Xg3));
        assert_eq!(VendorProtocol::Xg3.name(), "xg3");
        assert_eq!(
            VendorProtocol::from_name("transfox"),
            Some(VendorProtocol::Transfox)
        );
        assert_eq!(VendorProtocol::Transfox.name(), "transfox");
        assert_eq!(
            VendorProtocol::from_name("paragon"),
            Some(VendorProtocol::Paragon)
        );
        assert_eq!(VendorProtocol::Paragon.name(), "paragon");
        assert_eq!(
            VendorProtocol::from_name("micom"),
            Some(VendorProtocol::Micom)
        );
        assert_eq!(VendorProtocol::Micom.name(), "micom");
        assert_eq!(
            VendorProtocol::from_name("hiqsdr"),
            Some(VendorProtocol::Hiqsdr)
        );
        assert_eq!(VendorProtocol::Hiqsdr.name(), "hiqsdr");
        assert_eq!(VendorProtocol::from_name("wj"), Some(VendorProtocol::Wj));
        assert_eq!(VendorProtocol::Wj.name(), "wj");
        assert_eq!(VendorProtocol::from_name("nope"), None);
    }

    // Tests [@ANCHOR: radioctl_core_kenwood_dialect_name]
    // Tests [@ANCHOR: radioctl_core_kenwood_dialect_from_name]
    // Tests [@ANCHOR: radioctl_core_description_kenwood_hh_params]
    // Tests [@ANCHOR: radioctl_core_description_kenwood_dialect]
    #[test]
    fn kenwood_dialect_names_round_trip() {
        for d in [
            KenwoodDialect::Classic,
            KenwoodDialect::Ts890,
            KenwoodDialect::Ts440,
            KenwoodDialect::Ts450,
            KenwoodDialect::Ts990,
            KenwoodDialect::R5000,
            KenwoodDialect::Trc80,
        ] {
            assert_eq!(KenwoodDialect::from_name(d.name()), Some(d));
        }
        assert_eq!(KenwoodDialect::from_name("ts2000"), None);
        assert_eq!(KenwoodDialect::default(), KenwoodDialect::Classic);
    }

    // Tests [@ANCHOR: radioctl_core_receiver_protocol_name]
    // Tests [@ANCHOR: radioctl_core_receiver_protocol_from_name]
    // Tests [@ANCHOR: radioctl_core_description_receiver_params]
    // Tests [@ANCHOR: radioctl_core_description_receiver_protocol]
    // Tests [@ANCHOR: radioctl_core_rigfile_receiver_section]
    #[test]
    fn receiver_protocol_names_round_trip() {
        for p in [
            ReceiverProtocol::Aor,
            ReceiverProtocol::Uniden,
            ReceiverProtocol::Jrc,
            ReceiverProtocol::RohdeSchwarz,
            ReceiverProtocol::IcomPcr,
            ReceiverProtocol::IcomMarine,
        ] {
            assert_eq!(ReceiverProtocol::from_name(p.name()), Some(p));
        }
        assert_eq!(ReceiverProtocol::from_name("winradio"), None);
    }

    // Tests [@ANCHOR: radioctl_core_description_ic7300]
    // Tests [@ANCHOR: radioctl_core_description_civ_command_set]
    // Tests [@ANCHOR: radioctl_core_description_civ_main_sub]
    // Tests [@ANCHOR: radioctl_core_description_civ_params]
    // Tests [@ANCHOR: radioctl_core_description_family]
    #[test]
    fn ic7300_is_civ_at_0x94() {
        let desc = RigDescription::ic7300();
        assert_eq!(desc.family, Family::IcomCiv);
        assert_eq!(desc.civ.as_ref().map(|c| c.address), Some(0x94));
        assert!(desc.kenwood.is_none());
        assert!(desc.capabilities.has(Capability::ReadPtt));
    }

    // Tests [@ANCHOR: radioctl_core_description_ts2000]
    // Tests [@ANCHOR: radioctl_core_description_kenwood_params]
    // Tests [@ANCHOR: radioctl_core_description_ky_params]
    // Tests [@ANCHOR: radioctl_core_description_ky_stop]
    // Tests [@ANCHOR: radioctl_core_description_ky_form]
    #[test]
    fn ts2000_is_kenwood_without_ptt_readback() {
        let desc = RigDescription::ts2000();
        assert_eq!(desc.family, Family::KenwoodAscii);
        assert_eq!(desc.kenwood.as_ref().map(|k| k.model_id), Some(19));
        assert!(!desc.capabilities.has(Capability::ReadPtt));
        assert!(desc.capabilities.has(Capability::SetPtt));
    }
}
