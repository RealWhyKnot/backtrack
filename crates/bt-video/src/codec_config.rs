use bt_core::media::VideoCodec;
use bt_num::saturate;

use crate::annexb::{
    self, H264_PPS, H264_SPS, HEVC_PPS, HEVC_SPS, HEVC_VPS, OBU_SEQUENCE_HEADER, h264_type,
    hevc_type, nal_units,
};
use crate::bitstream::{BitReader, unescape};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ParameterSets {
    pub vps: Vec<Vec<u8>>,
    pub sps: Vec<Vec<u8>>,
    pub pps: Vec<Vec<u8>>,
}

impl ParameterSets {
    pub(crate) fn collect(codec: VideoCodec, annexb: &[u8]) -> ParameterSets {
        let mut sets = ParameterSets::default();
        for nal in nal_units(annexb) {
            let list = match codec {
                VideoCodec::H264 => match h264_type(nal) {
                    H264_SPS => &mut sets.sps,
                    H264_PPS => &mut sets.pps,
                    _ => continue,
                },
                VideoCodec::Hevc => match hevc_type(nal) {
                    HEVC_VPS => &mut sets.vps,
                    HEVC_SPS => &mut sets.sps,
                    HEVC_PPS => &mut sets.pps,
                    _ => continue,
                },
                VideoCodec::Av1 => continue,
            };
            if !list.iter().any(|known| known == nal) {
                list.push(nal.to_vec());
            }
        }
        sets
    }
}

pub(crate) fn codec_private(codec: VideoCodec, data: &[u8]) -> Option<Vec<u8>> {
    match codec {
        VideoCodec::H264 => {
            let sets = ParameterSets::collect(codec, data);
            avcc(&sets.sps, &sets.pps)
        }
        VideoCodec::Hevc => {
            let sets = ParameterSets::collect(codec, data);
            hvcc(&sets.vps, &sets.sps, &sets.pps)
        }
        VideoCodec::Av1 => {
            if data.first() == Some(&0x81) && data.len() > 4 {
                return Some(data.to_vec());
            }
            annexb::obus(data)
                .into_iter()
                .find(|obu| obu.kind == OBU_SEQUENCE_HEADER)
                .and_then(|obu| av1c(obu.whole, obu.payload))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AvcSpsInfo {
    pub profile_idc: u8,
    pub compatibility: u8,
    pub level_idc: u8,
    pub chroma_format_idc: u32,
    pub bit_depth_luma_minus8: u32,
    pub bit_depth_chroma_minus8: u32,
}

pub(crate) fn parse_avc_sps(sps: &[u8]) -> Option<AvcSpsInfo> {
    let rbsp = unescape(sps);
    let mut reader = BitReader::new(rbsp.get(1..)?);
    let profile_idc = saturate::<u8, _>(reader.bits(8)?);
    let compatibility = saturate::<u8, _>(reader.bits(8)?);
    let level_idc = saturate::<u8, _>(reader.bits(8)?);
    reader.ue()?;
    let mut info = AvcSpsInfo {
        profile_idc,
        compatibility,
        level_idc,
        chroma_format_idc: 1,
        bit_depth_luma_minus8: 0,
        bit_depth_chroma_minus8: 0,
    };
    if matches!(
        profile_idc,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        info.chroma_format_idc = reader.ue()?;
        if info.chroma_format_idc == 3 {
            reader.skip(1)?;
        }
        info.bit_depth_luma_minus8 = reader.ue()?;
        info.bit_depth_chroma_minus8 = reader.ue()?;
    }
    Some(info)
}

fn has_high_profile_fields(profile_idc: u8) -> bool {
    matches!(profile_idc, 100 | 110 | 122 | 144)
}

pub(crate) fn avcc(sps: &[Vec<u8>], pps: &[Vec<u8>]) -> Option<Vec<u8>> {
    let first = sps.first()?;
    if pps.is_empty() {
        return None;
    }
    let info = parse_avc_sps(first)?;
    let mut out = vec![
        1,
        info.profile_idc,
        info.compatibility,
        info.level_idc,
        0xff,
        0xe0 | saturate::<u8, _>(sps.len()),
    ];
    for set in sps {
        out.extend_from_slice(&saturate::<u16, _>(set.len()).to_be_bytes());
        out.extend_from_slice(set);
    }
    out.push(saturate::<u8, _>(pps.len()));
    for set in pps {
        out.extend_from_slice(&saturate::<u16, _>(set.len()).to_be_bytes());
        out.extend_from_slice(set);
    }
    if has_high_profile_fields(info.profile_idc) {
        out.push(0xfc | saturate::<u8, _>(info.chroma_format_idc));
        out.push(0xf8 | saturate::<u8, _>(info.bit_depth_luma_minus8));
        out.push(0xf8 | saturate::<u8, _>(info.bit_depth_chroma_minus8));
        out.push(0);
    }
    Some(out)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HevcSpsInfo {
    pub general_profile_tier_level: [u8; 12],
    pub max_sub_layers: u8,
    pub temporal_id_nested: bool,
    pub chroma_format_idc: u32,
    pub width: u32,
    pub height: u32,
    pub bit_depth_luma_minus8: u32,
    pub bit_depth_chroma_minus8: u32,
}

pub(crate) fn parse_hevc_sps(sps: &[u8]) -> Option<HevcSpsInfo> {
    let rbsp = unescape(sps);
    let body = rbsp.get(2..)?;
    let mut reader = BitReader::new(body);
    reader.skip(4)?;
    let max_sub_layers_minus1 = saturate::<u8, _>(reader.bits(3)?);
    let temporal_id_nested = reader.flag()?;
    let mut general_profile_tier_level = [0u8; 12];
    general_profile_tier_level.copy_from_slice(body.get(1..13)?);
    reader.skip(96)?;
    let mut profile_present = [false; 8];
    let mut level_present = [false; 8];
    for idx in 0..saturate::<usize, _>(max_sub_layers_minus1) {
        profile_present[idx] = reader.flag()?;
        level_present[idx] = reader.flag()?;
    }
    if max_sub_layers_minus1 > 0 {
        for _ in max_sub_layers_minus1..8 {
            reader.skip(2)?;
        }
    }
    for idx in 0..saturate::<usize, _>(max_sub_layers_minus1) {
        if profile_present[idx] {
            reader.skip(88)?;
        }
        if level_present[idx] {
            reader.skip(8)?;
        }
    }
    reader.ue()?;
    let chroma_format_idc = reader.ue()?;
    if chroma_format_idc == 3 {
        reader.skip(1)?;
    }
    let mut width = reader.ue()?;
    let mut height = reader.ue()?;
    if reader.flag()? {
        let (sub_w, sub_h) = match chroma_format_idc {
            1 => (2, 2),
            2 => (2, 1),
            _ => (1, 1),
        };
        let left = reader.ue()?;
        let right = reader.ue()?;
        let top = reader.ue()?;
        let bottom = reader.ue()?;
        width = width.saturating_sub(sub_w * (left + right));
        height = height.saturating_sub(sub_h * (top + bottom));
    }
    let bit_depth_luma_minus8 = reader.ue()?;
    let bit_depth_chroma_minus8 = reader.ue()?;
    Some(HevcSpsInfo {
        general_profile_tier_level,
        max_sub_layers: max_sub_layers_minus1 + 1,
        temporal_id_nested,
        chroma_format_idc,
        width,
        height,
        bit_depth_luma_minus8,
        bit_depth_chroma_minus8,
    })
}

pub(crate) fn hvcc(vps: &[Vec<u8>], sps: &[Vec<u8>], pps: &[Vec<u8>]) -> Option<Vec<u8>> {
    if vps.is_empty() || pps.is_empty() {
        return None;
    }
    let info = parse_hevc_sps(sps.first()?)?;
    let mut out = Vec::with_capacity(64);
    out.push(1);
    out.extend_from_slice(&info.general_profile_tier_level);
    out.extend_from_slice(&0xf000u16.to_be_bytes());
    out.push(0xfc);
    out.push(0xfc | saturate::<u8, _>(info.chroma_format_idc));
    out.push(0xf8 | saturate::<u8, _>(info.bit_depth_luma_minus8));
    out.push(0xf8 | saturate::<u8, _>(info.bit_depth_chroma_minus8));
    out.extend_from_slice(&0u16.to_be_bytes());
    out.push(((info.max_sub_layers & 7) << 3) | (u8::from(info.temporal_id_nested) << 2) | 3);
    out.push(3);
    for (kind, sets) in [(HEVC_VPS, vps), (HEVC_SPS, sps), (HEVC_PPS, pps)] {
        out.push(0x80 | kind);
        out.extend_from_slice(&saturate::<u16, _>(sets.len()).to_be_bytes());
        for set in sets {
            out.extend_from_slice(&saturate::<u16, _>(set.len()).to_be_bytes());
            out.extend_from_slice(set);
        }
    }
    Some(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) struct Av1SequenceInfo {
    pub profile: u8,
    pub level: u8,
    pub tier: u8,
    pub high_bitdepth: bool,
    pub twelve_bit: bool,
    pub monochrome: bool,
    pub subsampling: Subsampling,
    pub chroma_sample_position: u8,
    pub max_width: u32,
    pub max_height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) struct Subsampling {
    pub horizontal: bool,
    pub vertical: bool,
}

pub(crate) fn parse_av1_sequence_header(payload: &[u8]) -> Option<Av1SequenceInfo> {
    let mut reader = BitReader::new(payload);
    let mut info = Av1SequenceInfo {
        profile: saturate::<u8, _>(reader.bits(3)?),
        ..Av1SequenceInfo::default()
    };
    reader.skip(1)?;
    let reduced = reader.flag()?;
    if reduced {
        info.level = saturate::<u8, _>(reader.bits(5)?);
    } else {
        read_operating_points(&mut reader, &mut info)?;
    }
    let width_bits = reader.bits32(4)? + 1;
    let height_bits = reader.bits32(4)? + 1;
    info.max_width = reader.bits32(width_bits)? + 1;
    info.max_height = reader.bits32(height_bits)? + 1;
    if !reduced && reader.flag()? {
        reader.skip(7)?;
    }
    reader.skip(3)?;
    if !reduced {
        reader.skip(4)?;
        let order_hint = reader.flag()?;
        if order_hint {
            reader.skip(2)?;
        }
        let force_screen_content_tools = if reader.flag()? { 2 } else { reader.bits(1)? };
        if force_screen_content_tools > 0 && !reader.flag()? {
            reader.skip(1)?;
        }
        if order_hint {
            reader.skip(3)?;
        }
    }
    reader.skip(3)?;
    read_color_config(&mut reader, &mut info)?;
    Some(info)
}

fn read_operating_points(reader: &mut BitReader<'_>, info: &mut Av1SequenceInfo) -> Option<()> {
    let mut decoder_model_info_present = false;
    let mut buffer_delay_length = 0u32;
    if reader.flag()? {
        reader.skip(64)?;
        if reader.flag()? {
            reader.uvlc()?;
        }
        decoder_model_info_present = reader.flag()?;
        if decoder_model_info_present {
            buffer_delay_length = reader.bits32(5)? + 1;
            reader.skip(32)?;
            reader.skip(10)?;
        }
    }
    let initial_display_delay_present = reader.flag()?;
    let operating_points = reader.bits(5)? + 1;
    for idx in 0..operating_points {
        reader.skip(12)?;
        let level = saturate::<u8, _>(reader.bits(5)?);
        let tier = if level > 7 {
            saturate::<u8, _>(reader.bits(1)?)
        } else {
            0
        };
        if idx == 0 {
            info.level = level;
            info.tier = tier;
        }
        if decoder_model_info_present && reader.flag()? {
            reader.skip(saturate::<usize, _>(buffer_delay_length) * 2 + 1)?;
        }
        if initial_display_delay_present && reader.flag()? {
            reader.skip(4)?;
        }
    }
    Some(())
}

fn read_color_config(reader: &mut BitReader<'_>, info: &mut Av1SequenceInfo) -> Option<()> {
    info.high_bitdepth = reader.flag()?;
    if info.profile == 2 && info.high_bitdepth {
        info.twelve_bit = reader.flag()?;
    }
    info.monochrome = if info.profile == 1 {
        false
    } else {
        reader.flag()?
    };
    let (mut primaries, mut transfer, mut matrix) = (2u64, 2u64, 2u64);
    if reader.flag()? {
        primaries = reader.bits(8)?;
        transfer = reader.bits(8)?;
        matrix = reader.bits(8)?;
    }
    if info.monochrome {
        info.subsampling.horizontal = true;
        info.subsampling.vertical = true;
        return Some(());
    }
    if primaries == 1 && transfer == 13 && matrix == 0 {
        return Some(());
    }
    reader.skip(1)?;
    match info.profile {
        0 => {
            info.subsampling.horizontal = true;
            info.subsampling.vertical = true;
        }
        1 => {}
        _ => {
            if info.twelve_bit {
                info.subsampling.horizontal = reader.flag()?;
                info.subsampling.vertical = if info.subsampling.horizontal {
                    reader.flag()?
                } else {
                    false
                };
            } else {
                info.subsampling.horizontal = true;
            }
        }
    }
    if info.subsampling.horizontal && info.subsampling.vertical {
        info.chroma_sample_position = saturate::<u8, _>(reader.bits(2)?);
    }
    Some(())
}

pub(crate) fn av1c(sequence_header_obu: &[u8], payload: &[u8]) -> Option<Vec<u8>> {
    let info = parse_av1_sequence_header(payload)?;
    let mut out = vec![
        0x81,
        (info.profile << 5) | (info.level & 0x1f),
        (info.tier << 7)
            | (u8::from(info.high_bitdepth) << 6)
            | (u8::from(info.twelve_bit) << 5)
            | (u8::from(info.monochrome) << 4)
            | (u8::from(info.subsampling.horizontal) << 3)
            | (u8::from(info.subsampling.vertical) << 2)
            | (info.chroma_sample_position & 3),
        0,
    ];
    out.extend_from_slice(sequence_header_obu);
    Some(out)
}
