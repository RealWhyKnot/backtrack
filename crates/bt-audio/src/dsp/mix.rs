use bt_num::float_to_int;

const KNEE: f32 = 0.85;

pub(crate) fn soft_clip(sample: f32) -> f32 {
    let magnitude = sample.abs();
    if magnitude <= KNEE {
        return sample;
    }
    let room = 1.0 - KNEE;
    let shaped = KNEE + room * ((magnitude - KNEE) / room).tanh();
    shaped.copysign(sample)
}

pub(crate) fn mix_into(out: &mut [f32], input: &[f32], gain: f32) {
    if gain.to_bits() == 1.0f32.to_bits() {
        for (dst, src) in out.iter_mut().zip(input) {
            *dst += src;
        }
    } else {
        for (dst, src) in out.iter_mut().zip(input) {
            *dst += src * gain;
        }
    }
}

pub(crate) fn to_pcm16(input: &[f32], out: &mut [i16]) {
    for (dst, src) in out.iter_mut().zip(input) {
        *dst = float_to_int::<i16, _>((soft_clip(*src) * 32_767.0).round());
    }
}
