// SPDX-License-Identifier: AGPL-3.0-or-later
//! Classic FT8 Hound (DXpedition mode, the calling side): what a Hound answers when it decodes the Fox, and
//! where it transmits. Facts: docs/references/FOX_SPEC.md. WSJT-X is a test oracle only.

// [@ANCHOR: ham_digital_modes_hound_phase]
/// Where the Hound is in the QSO.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Nothing answered yet.
    Calling,
    /// The report reply was prepared but not yet sent.
    ReplyPending,
    /// The report reply has been sent once.
    ReplySent,
}

// [@ANCHOR: ham_digital_modes_hound_reaction]
/// What the Hound should do after a decode.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HoundReaction {
    /// The "R+rpt" message to send and the audio frequency to send it on (the Fox's own frequency).
    pub reply: Option<(String, i32)>,
    /// The Fox confirmed the QSO (RR73): log it and stop transmitting.
    pub qso_complete: bool,
}

// [@ANCHOR: ham_digital_modes_hound]
/// One Hound's side of a classic Fox QSO.
#[derive(Clone, Debug)]
pub struct Hound {
    my_call: String,
    fox_call: String,
    phase: Phase,
    fox_freq: i32,
}

// [@ANCHOR: ftx_hound_is_signed_report]
fn is_signed_report(w: &str) -> Option<i32> {
    let b = w.as_bytes();
    if b.len() == 3
        && (b[0] == b'+' || b[0] == b'-')
        && b[1].is_ascii_digit()
        && b[2].is_ascii_digit()
    {
        w.parse().ok().filter(|v| (-50..=49).contains(v))
    } else {
        None
    }
}

fn bare(w: &str) -> &str {
    w.trim_start_matches('<').trim_end_matches('>')
}

impl Hound {
    /// A Hound `my_call` working the Fox `fox_call`.
    // [@ANCHOR: ftx_hound_new]
    pub fn new(my_call: &str, fox_call: &str) -> Hound {
        Hound {
            my_call: my_call.to_uppercase(),
            fox_call: fox_call.to_uppercase(),
            phase: Phase::Calling,
            fox_freq: 0,
        }
    }

    /// The call message ("FOXCALL MYCALL GRID") to send on a free frequency between 1000 and 4000 Hz.
    // [@ANCHOR: ftx_hound_call_text]
    pub fn call_text(&self, grid: &str) -> String {
        format!("{} {} {grid}", self.fox_call, self.my_call)
    }

    /// React to one decoded message: its text, the signal-to-noise ratio the receiver measured for it (dB in
    /// 2500 Hz) and its audio frequency in Hz. A report from the Fox ("MYCALL FOXCALL -13", or the second half
    /// of "OTHER RR73; MYCALL <FOXCALL> -13") prepares the reply "FOXCALL MYCALL R-11" (our own SNR of the Fox)
    /// on the Fox's frequency; "MYCALL RR73; ..." or "MYCALL FOXCALL RR73" after a reply completes the QSO.
    // [@ANCHOR: ftx_hound_on_decode]
    pub fn on_decode(&mut self, text: &str, snr_db: i32, freq_hz: i32) -> HoundReaction {
        let w: Vec<&str> = text.split_whitespace().collect();
        let me = self.my_call.as_str();
        let fox = self.fox_call.as_str();
        let mut out = HoundReaction::default();
        let report_to_me = match w.as_slice() {
            [dest, sender, x] if bare(sender) == fox && bare(dest) == me => {
                if *x == "RR73" && self.phase != Phase::Calling {
                    out.qso_complete = true;
                }
                is_signed_report(x)
            }
            [first, "RR73;", other, f, x] if bare(f) == fox || bare(f) == "..." => {
                if bare(first) == me && is_signed_report(x).is_some() {
                    out.qso_complete = true;
                }
                if bare(other) == me {
                    is_signed_report(x)
                } else {
                    None
                }
            }
            _ => None,
        };
        if report_to_me.is_some() {
            let sent = snr_db.clamp(-30, 32);
            self.fox_freq = freq_hz;
            self.phase = Phase::ReplyPending;
            out.reply = Some((format!("{fox} {me} R{sent:+03}"), freq_hz));
        }
        out
    }

    /// Called as a transmission starts: the frequency to set, if any. `report_selected` is true when the
    /// message to send is the "R+rpt" reply. A call below 999 Hz moves to `random_hz` (the caller picks one in
    /// 1000..3000); a repeat of the reply moves 300 Hz up from a Fox at or below 600 Hz, else 300 Hz down.
    // [@ANCHOR: ftx_hound_tx_frequency]
    pub fn tx_frequency(
        &mut self,
        report_selected: bool,
        current_hz: i32,
        random_hz: i32,
    ) -> Option<i32> {
        let mut set = None;
        if current_hz < 999 && !report_selected {
            set = Some(random_hz);
        }
        if self.phase == Phase::ReplySent && report_selected {
            set = Some(if self.fox_freq <= 600 {
                self.fox_freq + 300
            } else {
                self.fox_freq - 300
            });
        }
        if self.phase == Phase::ReplyPending {
            self.phase = Phase::ReplySent;
        }
        set
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests [@ANCHOR: ftx_hound_new]
    // Tests [@ANCHOR: ftx_hound_call_text]
    #[test]
    fn call_text_is_fox_then_me_then_grid() {
        assert_eq!(
            Hound::new("k1abc", "kh1dx").call_text("FN42"),
            "KH1DX K1ABC FN42"
        );
    }

    // Tests [@ANCHOR: ftx_hound_on_decode]
    #[test]
    fn a_report_prepares_the_reply_on_the_fox_frequency() {
        let mut h = Hound::new("K1ABC", "KH1DX");
        let r = h.on_decode("K1ABC KH1DX -13", -11, 420);
        assert_eq!(r.reply, Some(("KH1DX K1ABC R-11".to_string(), 420)));
        assert!(!r.qso_complete);
        // Positive and single-digit reports are zero padded.
        let r = h.on_decode("K1ABC KH1DX -13", 5, 360);
        assert_eq!(r.reply.unwrap().0, "KH1DX K1ABC R+05");
    }

    // Tests [@ANCHOR: ftx_hound_on_decode]
    #[test]
    fn the_second_half_of_an_rr73_message_is_a_report_to_us() {
        let mut h = Hound::new("W9XYZ", "KH1DX");
        let r = h.on_decode("K1ABC RR73; W9XYZ <KH1DX> -17", -20, 480);
        assert_eq!(r.reply, Some(("KH1DX W9XYZ R-20".to_string(), 480)));
        assert!(!r.qso_complete);
        let r = h.on_decode("K1ABC RR73; W9XYZ <...> -17", 99, 480);
        assert_eq!(r.reply.unwrap().0, "KH1DX W9XYZ R+32");
    }

    // Tests [@ANCHOR: ftx_hound_on_decode]
    #[test]
    fn rr73_to_us_completes_the_qso_in_either_form() {
        let mut h = Hound::new("K1ABC", "KH1DX");
        let r = h.on_decode("K1ABC RR73; W9XYZ <KH1DX> -17", -3, 480);
        assert!(r.qso_complete && r.reply.is_none());
        let mut h = Hound::new("K1ABC", "KH1DX");
        // A bare RR73 before we replied is not ours to log.
        assert!(!h.on_decode("K1ABC KH1DX RR73", -3, 480).qso_complete);
        h.on_decode("K1ABC KH1DX -13", -3, 480);
        assert!(h.on_decode("K1ABC KH1DX RR73", -3, 480).qso_complete);
    }

    // Tests [@ANCHOR: ftx_hound_on_decode]
    #[test]
    fn other_stations_and_other_foxes_are_ignored() {
        let mut h = Hound::new("K1ABC", "KH1DX");
        for t in [
            "W9XYZ KH1DX -13",
            "K1ABC G4AAA -13",
            "K1ABC KH1DX FN42",
            "CQ KH1DX AJ10",
            "W9XYZ RR73; G4AAA <KH1DX> -09",
            "K1ABC RR73; W9XYZ <G4AAA> -09",
        ] {
            assert_eq!(h.on_decode(t, 0, 400), HoundReaction::default(), "{t}");
        }
    }

    // Tests [@ANCHOR: ftx_hound_tx_frequency]
    #[test]
    fn transmit_frequency_follows_the_fox() {
        let mut h = Hound::new("K1ABC", "KH1DX");
        // Calling from a frequency below the Hound range moves into it.
        assert_eq!(h.tx_frequency(false, 500, 1700), Some(1700));
        assert_eq!(h.tx_frequency(false, 1500, 1700), None);
        h.on_decode("K1ABC KH1DX -13", -11, 420);
        // First reply: the frequency was already set to the Fox's; it only advances the phase.
        assert_eq!(h.tx_frequency(true, 420, 1700), None);
        // A repeat goes 300 Hz up for a Fox at or below 600 Hz, down above.
        assert_eq!(h.tx_frequency(true, 420, 1700), Some(720));
        let mut h = Hound::new("K1ABC", "KH1DX");
        h.on_decode("K1ABC KH1DX -13", -11, 800);
        h.tx_frequency(true, 800, 1700);
        assert_eq!(h.tx_frequency(true, 800, 1700), Some(500));
    }

    // Tests [@ANCHOR: ftx_hound_is_signed_report]
    #[test]
    fn is_signed_report_takes_a_sign_and_two_digits_in_range() {
        assert_eq!(is_signed_report("-13"), Some(-13));
        assert_eq!(is_signed_report("+05"), Some(5));
        assert_eq!(is_signed_report("-50"), Some(-50));
        for w in ["+50", "-51", "13", "R-13", "+5", "RR73", "-1a"] {
            assert_eq!(is_signed_report(w), None, "{w}");
        }
    }
}
