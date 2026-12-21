use bt_core::media::VideoCodec;
use bt_num::saturate;

use crate::bitstream::leb128;

pub(crate) fn is_annexb(data: &[u8]) -> bool {
    data.starts_with(&[0, 0, 1]) || data.starts_with(&[0, 0, 0, 1])
}

pub(crate) fn nal_units(data: &[u8]) -> NalUnits<'_> {
    NalUnits { data, pos: 0 }
}

pub(crate) struct NalUnits<'buf> {
    data: &'buf [u8],
    pos: usize,
}

fn find_start_code(data: &[u8], from: usize) -> Option<(usize, usize)> {
    let mut index = from;
    while index + 3 <= data.len() {
        if data[index] == 0 && data[index + 1] == 0 {
            if data[index + 2] == 1 {
                return Some((index, 3));
            }
            if data[index + 2] == 0 && index + 3 < data.len() && data[index + 3] == 1 {
                return Some((index, 4));
            }
        }
        index += 1;
    }
    None
}

impl<'buf> Iterator for NalUnits<'buf> {
    type Item = &'buf [u8];

    fn next(&mut self) -> Option<&'buf [u8]> {
        loop {
            let (start, len) = find_start_code(self.data, self.pos)?;
            let body = start + len;
            let end = find_start_code(self.data, body).map_or(self.data.len(), |(pos, _)| pos);
            self.pos = end;
            let mut nal = &self.data[body..end];
            while let [rest @ .., 0] = nal {
                nal = rest;
            }
            if !nal.is_empty() {
                return Some(nal);
            }
        }
    }
}

pub(crate) fn h264_type(nal: &[u8]) -> u8 {
    nal.first().map_or(0, |byte| byte & 0x1f)
}

pub(crate) fn hevc_type(nal: &[u8]) -> u8 {
    nal.first().map_or(0, |byte| (byte >> 1) & 0x3f)
}

pub(crate) const H264_IDR: u8 = 5;
pub(crate) const H264_SPS: u8 = 7;
pub(crate) const H264_PPS: u8 = 8;
pub(crate) const H264_AUD: u8 = 9;
pub(crate) const HEVC_VPS: u8 = 32;
pub(crate) const HEVC_SPS: u8 = 33;
pub(crate) const HEVC_PPS: u8 = 34;
pub(crate) const HEVC_AUD: u8 = 35;

pub(crate) fn is_access_unit_delimiter(codec: VideoCodec, nal: &[u8]) -> bool {
    match codec {
        VideoCodec::H264 => h264_type(nal) == H264_AUD,
        VideoCodec::Hevc => hevc_type(nal) == HEVC_AUD,
        VideoCodec::Av1 => false,
    }
}

pub(crate) fn is_idr(codec: VideoCodec, nal: &[u8]) -> bool {
    match codec {
        VideoCodec::H264 => h264_type(nal) == H264_IDR,
        VideoCodec::Hevc => (16..=21).contains(&hevc_type(nal)),
        VideoCodec::Av1 => false,
    }
}

pub(crate) fn contains_idr(codec: VideoCodec, annexb: &[u8]) -> bool {
    nal_units(annexb).any(|nal| is_idr(codec, nal))
}

pub(crate) fn to_length_prefixed(codec: VideoCodec, annexb: &[u8], out: &mut Vec<u8>) {
    out.clear();
    for nal in nal_units(annexb) {
        if is_access_unit_delimiter(codec, nal) {
            continue;
        }
        out.extend_from_slice(&saturate::<u32, _>(nal.len()).to_be_bytes());
        out.extend_from_slice(nal);
    }
}

pub(crate) const OBU_SEQUENCE_HEADER: u8 = 1;
pub(crate) const OBU_TEMPORAL_DELIMITER: u8 = 2;

pub(crate) struct Obu<'buf> {
    pub kind: u8,
    pub whole: &'buf [u8],
    pub payload: &'buf [u8],
}

pub(crate) fn obus(data: &[u8]) -> Vec<Obu<'_>> {
    let mut list = Vec::new();
    let mut pos = 0usize;
    while pos < data.len() {
        let header = data[pos];
        let kind = (header >> 3) & 0x0f;
        let has_extension = header & 0x04 != 0;
        let has_size = header & 0x02 != 0;
        let mut cursor = pos + 1 + usize::from(has_extension);
        let size = if has_size {
            let Some((size, used)) = data.get(cursor..).and_then(leb128) else {
                break;
            };
            cursor += used;
            saturate::<usize, _>(size)
        } else {
            data.len().saturating_sub(cursor)
        };
        let end = cursor + size;
        if end > data.len() {
            break;
        }
        list.push(Obu {
            kind,
            whole: &data[pos..end],
            payload: &data[cursor..end],
        });
        pos = end;
    }
    list
}

pub(crate) fn strip_temporal_delimiters(data: &[u8], out: &mut Vec<u8>) {
    out.clear();
    let units = obus(data);
    if units.is_empty() {
        out.extend_from_slice(data);
        return;
    }
    for obu in units {
        if obu.kind != OBU_TEMPORAL_DELIMITER {
            out.extend_from_slice(obu.whole);
        }
    }
}
