use num_traits::{AsPrimitive, Bounded, Float, NumCast, PrimInt, ToPrimitive, Zero};

pub fn truncate<Target, From>(value: From) -> Target
where
    Target: PrimInt + 'static,
    From: PrimInt + AsPrimitive<Target>,
{
    value.as_()
}

pub fn saturate<Target, From>(value: From) -> Target
where
    Target: TryFrom<From> + Bounded,
    From: Zero + PartialOrd + Copy,
{
    Target::try_from(value).unwrap_or_else(|_| {
        if value < From::zero() {
            Target::min_value()
        } else {
            Target::max_value()
        }
    })
}

pub fn float_to_int<Target, From>(value: From) -> Target
where
    Target: NumCast + Bounded + Zero,
    From: Float,
{
    if value.is_nan() {
        return Target::zero();
    }
    <Target as NumCast>::from(value).unwrap_or_else(|| {
        if value > From::zero() {
            Target::max_value()
        } else {
            Target::min_value()
        }
    })
}

pub fn int_to_f64<Int: ToPrimitive + Copy>(value: Int) -> f64 {
    value.to_f64().unwrap_or(f64::NAN)
}

pub fn int_to_f32<Int: ToPrimitive + Copy>(value: Int) -> f32 {
    value.to_f32().unwrap_or(f32::NAN)
}

#[must_use]
pub fn f64_to_f32(value: f64) -> f32 {
    value.to_f32().unwrap_or(if value < 0.0 {
        f32::NEG_INFINITY
    } else {
        f32::INFINITY
    })
}

#[must_use]
pub fn size_u32<Value>() -> u32 {
    saturate(size_of::<Value>())
}
