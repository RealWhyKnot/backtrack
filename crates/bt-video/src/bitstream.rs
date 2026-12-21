use bt_num::saturate;

pub(crate) struct BitReader<'buf> {
    data: &'buf [u8],
    pos: usize,
}

impl<'buf> BitReader<'buf> {
    pub(crate) fn new(data: &'buf [u8]) -> BitReader<'buf> {
        BitReader { data, pos: 0 }
    }

    pub(crate) fn bits(&mut self, count: u32) -> Option<u64> {
        let mut value = 0u64;
        for _ in 0..count {
            let byte = *self.data.get(self.pos / 8)?;
            let bit = (byte >> (7 - (self.pos % 8))) & 1;
            value = (value << 1) | u64::from(bit);
            self.pos += 1;
        }
        Some(value)
    }

    pub(crate) fn bits32(&mut self, count: u32) -> Option<u32> {
        self.bits(count).map(saturate::<u32, _>)
    }

    pub(crate) fn flag(&mut self) -> Option<bool> {
        self.bits(1).map(|bit| bit == 1)
    }

    pub(crate) fn skip(&mut self, count: usize) -> Option<()> {
        if self.pos + count > self.data.len() * 8 {
            return None;
        }
        self.pos += count;
        Some(())
    }

    pub(crate) fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0u32;
        while !self.flag()? {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        let rest = self.bits(zeros)?;
        Some(saturate::<u32, _>((1u64 << zeros) - 1 + rest))
    }

    pub(crate) fn uvlc(&mut self) -> Option<u32> {
        let mut zeros = 0u32;
        while !self.flag()? {
            zeros += 1;
            if zeros >= 32 {
                return Some(u32::MAX);
            }
        }
        let rest = self.bits(zeros)?;
        Some(saturate::<u32, _>((1u64 << zeros) - 1 + rest))
    }
}

pub(crate) fn unescape(nal: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len());
    let mut zeros = 0usize;
    for &byte in nal {
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        if byte == 0 {
            zeros += 1;
        } else {
            zeros = 0;
        }
        out.push(byte);
    }
    out
}

pub(crate) fn leb128(data: &[u8]) -> Option<(u64, usize)> {
    let mut value = 0u64;
    for (idx, &byte) in data.iter().take(8).enumerate() {
        value |= u64::from(byte & 0x7f) << (idx * 7);
        if byte & 0x80 == 0 {
            return Some((value, idx + 1));
        }
    }
    None
}
