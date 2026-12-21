use bt_num::saturate;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rect {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

pub(crate) fn letterbox(src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Rect {
    let full = Rect {
        left: 0,
        top: 0,
        right: dst_w,
        bottom: dst_h,
    };
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return full;
    }
    let even = |size: u64| (size & !1).max(2);
    let (width, height) = if u64::from(src_w) * u64::from(dst_h)
        >= u64::from(src_h) * u64::from(dst_w)
    {
        let height =
            (u64::from(src_h) * u64::from(dst_w) + u64::from(src_w) / 2) / u64::from(src_w);
        (u64::from(dst_w), even(height).min(u64::from(dst_h)))
    } else {
        let width = (u64::from(src_w) * u64::from(dst_h) + u64::from(src_h) / 2) / u64::from(src_h);
        (even(width).min(u64::from(dst_w)), u64::from(dst_h))
    };
    let left = ((u64::from(dst_w) - width) / 2) & !1;
    let top = ((u64::from(dst_h) - height) / 2) & !1;
    Rect {
        left: saturate::<u32, _>(left),
        top: saturate::<u32, _>(top),
        right: saturate::<u32, _>(left + width),
        bottom: saturate::<u32, _>(top + height),
    }
}
