use bt_num::{int_to_f32, saturate};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SampleKind {
    F32,
    I16,
    I24,
    I32,
}

impl SampleKind {
    pub(crate) fn bytes(self) -> usize {
        match self {
            SampleKind::F32 | SampleKind::I32 => 4,
            SampleKind::I16 => 2,
            SampleKind::I24 => 3,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StreamFormat {
    pub rate: u32,
    pub channels: u16,
    pub kind: SampleKind,
    pub channel_mask: u32,
}

impl StreamFormat {
    pub(crate) fn frame_bytes(&self) -> usize {
        self.kind.bytes() * saturate::<usize, _>(self.channels)
    }

    pub(crate) fn downmix(&self) -> Downmix {
        Downmix::for_layout(self.channels, self.channel_mask)
    }
}

const FRONT_LEFT: u32 = 0x1;
const FRONT_RIGHT: u32 = 0x2;
const FRONT_CENTER: u32 = 0x4;
const LOW_FREQUENCY: u32 = 0x8;
const BACK_LEFT: u32 = 0x10;
const BACK_RIGHT: u32 = 0x20;
const FRONT_LEFT_OF_CENTER: u32 = 0x40;
const FRONT_RIGHT_OF_CENTER: u32 = 0x80;
const BACK_CENTER: u32 = 0x100;
const SIDE_LEFT: u32 = 0x200;
const SIDE_RIGHT: u32 = 0x400;
const MINUS_3_DB: f32 = std::f32::consts::FRAC_1_SQRT_2;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Downmix {
    gains: Vec<[f32; 2]>,
}

impl Downmix {
    pub(crate) fn for_layout(channels: u16, mask: u32) -> Downmix {
        let channels = saturate::<usize, _>(channels.max(1));
        if channels == 1 {
            return Downmix {
                gains: vec![[1.0, 1.0]],
            };
        }
        let mask = if saturate::<usize, _>(mask.count_ones()) == channels {
            mask
        } else {
            default_mask(channels)
        };
        let mut gains: Vec<[f32; 2]> = (0..32)
            .map(|shift| 1u32 << shift)
            .filter(|bit| mask & bit != 0)
            .map(speaker_gain)
            .take(channels)
            .collect();
        gains.resize(channels, [0.0, 0.0]);
        Downmix { gains }
    }

    pub(crate) fn apply(&self, kind: SampleKind, bytes: &[u8], out: &mut Vec<f32>) {
        let channels = self.gains.len();
        let width = kind.bytes();
        let frames = bytes.len() / (width * channels);
        out.reserve(frames * 2);
        for frame in bytes.chunks_exact(width * channels).take(frames) {
            let mut left = 0.0f32;
            let mut right = 0.0f32;
            for (gain, sample) in self.gains.iter().zip(frame.chunks_exact(width)) {
                let value = read_sample(kind, sample);
                left += gain[0] * value;
                right += gain[1] * value;
            }
            out.push(left);
            out.push(right);
        }
    }
}

fn default_mask(channels: usize) -> u32 {
    match channels {
        3 => FRONT_LEFT | FRONT_RIGHT | FRONT_CENTER,
        4 => FRONT_LEFT | FRONT_RIGHT | BACK_LEFT | BACK_RIGHT,
        5 => FRONT_LEFT | FRONT_RIGHT | FRONT_CENTER | BACK_LEFT | BACK_RIGHT,
        6 => FRONT_LEFT | FRONT_RIGHT | FRONT_CENTER | LOW_FREQUENCY | BACK_LEFT | BACK_RIGHT,
        8 => {
            FRONT_LEFT
                | FRONT_RIGHT
                | FRONT_CENTER
                | LOW_FREQUENCY
                | BACK_LEFT
                | BACK_RIGHT
                | SIDE_LEFT
                | SIDE_RIGHT
        }
        _ => FRONT_LEFT | FRONT_RIGHT,
    }
}

fn speaker_gain(bit: u32) -> [f32; 2] {
    match bit {
        FRONT_LEFT => [1.0, 0.0],
        FRONT_RIGHT => [0.0, 1.0],
        FRONT_CENTER => [MINUS_3_DB, MINUS_3_DB],
        BACK_LEFT | SIDE_LEFT | FRONT_LEFT_OF_CENTER => [MINUS_3_DB, 0.0],
        BACK_RIGHT | SIDE_RIGHT | FRONT_RIGHT_OF_CENTER => [0.0, MINUS_3_DB],
        BACK_CENTER => [0.5, 0.5],
        _ => [0.0, 0.0],
    }
}

fn read_sample(kind: SampleKind, bytes: &[u8]) -> f32 {
    match kind {
        SampleKind::F32 => f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        SampleKind::I16 => f32::from(i16::from_le_bytes([bytes[0], bytes[1]])) / 32_768.0,
        SampleKind::I24 => {
            let value = i32::from_le_bytes([0, bytes[0], bytes[1], bytes[2]]) >> 8;
            int_to_f32(value) / 8_388_608.0
        }
        SampleKind::I32 => {
            int_to_f32(i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
                / 2_147_483_648.0
        }
    }
}
