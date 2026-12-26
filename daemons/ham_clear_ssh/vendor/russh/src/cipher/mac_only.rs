// hams.com: added by ham_clear_ssh (patches/001-hams-clear.patch). Not part of upstream russh.
//! The `none` cipher of RFC 4253 6.3 with the negotiated MAC still on every packet. Upstream russh maps `none` to its
//! pre-key-exchange `Clear` cipher, which computes and checks no MAC.

use crate::mac::{Mac, MacAlgorithm};
use crate::Error;

pub struct MacOnly {}

pub struct Key {
    mac: Box<dyn Mac + Send>,
}

impl super::Cipher for MacOnly {
    fn needs_mac(&self) -> bool {
        true
    }

    fn key_len(&self) -> usize {
        0
    }

    fn make_opening_key(
        &self,
        _: &[u8],
        _: &[u8],
        mac_key: &[u8],
        mac: &dyn MacAlgorithm,
    ) -> Box<dyn super::OpeningKey + Send> {
        Box::new(Key {
            mac: mac.make_mac(mac_key),
        })
    }

    fn make_sealing_key(
        &self,
        _: &[u8],
        _: &[u8],
        mac_key: &[u8],
        mac: &dyn MacAlgorithm,
    ) -> Box<dyn super::SealingKey + Send> {
        Box::new(Key {
            mac: mac.make_mac(mac_key),
        })
    }
}

impl super::OpeningKey for Key {
    fn decrypt_packet_length(&self, _seqn: u32, packet_length: &[u8]) -> [u8; 4] {
        let mut out = [0; 4];
        out.copy_from_slice(packet_length);
        out
    }

    fn tag_len(&self) -> usize {
        self.mac.mac_len()
    }

    fn open<'a>(&mut self, seqn: u32, data_and_tag: &'a mut [u8]) -> Result<&'a [u8], Error> {
        let end = data_and_tag
            .len()
            .checked_sub(self.mac.mac_len())
            .ok_or(Error::PacketAuth)?;
        let (data, tag) = data_and_tag.split_at(end);
        if !self.mac.verify(seqn, data, tag) {
            return Err(Error::PacketAuth);
        }
        data.get(4..).ok_or(Error::PacketAuth)
    }
}

impl super::SealingKey for Key {
    fn padding_length(&self, payload: &[u8]) -> usize {
        let block_size = 8;
        let padding_len = block_size - ((5 + payload.len()) % block_size);
        if padding_len < 4 {
            padding_len + block_size
        } else {
            padding_len
        }
    }

    fn fill_padding(&self, padding_out: &mut [u8]) {
        padding_out.fill(0);
    }

    fn tag_len(&self) -> usize {
        self.mac.mac_len()
    }

    fn seal(&mut self, seqn: u32, data: &mut [u8], tag_out: &mut [u8]) {
        self.mac.compute(seqn, data, tag_out);
    }
}
