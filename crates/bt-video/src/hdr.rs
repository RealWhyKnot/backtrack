use bt_num::int_to_f32;

const SCRGB_REFERENCE_NITS: f32 = 80.0;
const SDR_WHITE_LEVEL_DIVISOR: f32 = 1000.0;
const TONEMAP_KNEE: f32 = 0.75;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HdrDisplayInfo {
    pub is_hdr: bool,
    pub max_luminance_nits: f32,
    pub sdr_white_nits: f32,
}

impl Default for HdrDisplayInfo {
    fn default() -> Self {
        Self {
            is_hdr: false,
            max_luminance_nits: 1000.0,
            sdr_white_nits: 200.0,
        }
    }
}

impl HdrDisplayInfo {
    #[must_use]
    pub(crate) fn hdr(max_luminance_nits: f32, sdr_white_nits: f32) -> Self {
        let sdr = if sdr_white_nits.is_finite() {
            sdr_white_nits.clamp(80.0, 480.0)
        } else {
            200.0
        };
        let peak = if max_luminance_nits.is_finite() && max_luminance_nits > sdr {
            max_luminance_nits.clamp(sdr, 10_000.0)
        } else {
            1000.0_f32.max(sdr * 2.0)
        };
        Self {
            is_hdr: true,
            max_luminance_nits: peak,
            sdr_white_nits: sdr,
        }
    }
}

#[must_use]
pub(crate) fn sdr_white_nits_from_level(sdr_white_level: u32) -> Option<f32> {
    if sdr_white_level == 0 {
        return None;
    }
    Some(int_to_f32(sdr_white_level) * (SCRGB_REFERENCE_NITS / SDR_WHITE_LEVEL_DIVISOR))
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ToneMapParams {
    pub white_scale: f32,
    pub knee: f32,
    pub peak_ratio: f32,
    pub padding: f32,
}

impl ToneMapParams {
    #[must_use]
    pub(crate) fn from_display(display: HdrDisplayInfo) -> Self {
        let clean = HdrDisplayInfo::hdr(display.max_luminance_nits, display.sdr_white_nits);
        Self {
            white_scale: SCRGB_REFERENCE_NITS / clean.sdr_white_nits,
            knee: TONEMAP_KNEE,
            peak_ratio: (clean.max_luminance_nits / clean.sdr_white_nits).max(1.0),
            padding: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CaptureFormat {
    Bgra8Sdr,
    Rgba16FloatHdr,
}

impl CaptureFormat {
    #[must_use]
    pub(crate) fn is_hdr(self) -> bool {
        matches!(self, Self::Rgba16FloatHdr)
    }
}

#[must_use]
pub(crate) fn select_capture_format(
    display: HdrDisplayInfo,
    fp16_supported: bool,
) -> CaptureFormat {
    if display.is_hdr && fp16_supported {
        CaptureFormat::Rgba16FloatHdr
    } else {
        CaptureFormat::Bgra8Sdr
    }
}
