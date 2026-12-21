use std::io;

use bt_num::saturate;

use super::SampleRef;
use crate::boxes::{Cursor, FourCc, find, invalid};

pub(super) fn table(stbl: &[u8], kind: FourCc) -> io::Result<Option<Cursor<'_>>> {
    Ok(match find(stbl, kind)? {
        Some(body) => {
            let mut cursor = Cursor::new(body);
            cursor.full_header()?;
            Some(cursor)
        }
        None => None,
    })
}

fn sample_durations(stbl: &[u8], sample_count: usize) -> io::Result<Vec<u32>> {
    let mut durations = Vec::with_capacity(sample_count);
    if let Some(mut cursor) = table(stbl, *b"stts")? {
        let entries = cursor.u32()?;
        for _ in 0..entries {
            let count = cursor.u32()?;
            let delta = cursor.u32()?;
            for _ in 0..count {
                if durations.len() == sample_count {
                    break;
                }
                durations.push(delta);
            }
        }
    }
    if durations.len() < sample_count {
        return Err(invalid("The timing table in this file is too short."));
    }
    Ok(durations)
}

fn composition_offsets(stbl: &[u8], sample_count: usize) -> io::Result<Vec<i64>> {
    let mut offsets = vec![0i64; sample_count];
    if let Some(mut cursor) = table(stbl, *b"ctts")? {
        let entries = cursor.u32()?;
        let mut at = 0;
        for _ in 0..entries {
            let count = cursor.u32()?;
            let offset = i64::from(cursor.i32()?);
            for _ in 0..count {
                if at == sample_count {
                    break;
                }
                offsets[at] = offset;
                at += 1;
            }
        }
    }
    Ok(offsets)
}

fn keyframe_flags(stbl: &[u8], sample_count: usize) -> io::Result<Vec<bool>> {
    let mut keyframes = vec![true; sample_count];
    if let Some(mut cursor) = table(stbl, *b"stss")? {
        keyframes.fill(false);
        let entries = cursor.u32()?;
        for _ in 0..entries {
            let at = saturate::<usize, _>(cursor.u32()?);
            if at >= 1 && at <= sample_count {
                keyframes[at - 1] = true;
            }
        }
    }
    Ok(keyframes)
}

fn chunk_offsets(stbl: &[u8]) -> io::Result<Vec<u64>> {
    if let Some(mut cursor) = table(stbl, *b"stco")? {
        let entries = cursor.u32()?;
        (0..entries).map(|_| cursor.u32().map(u64::from)).collect()
    } else if let Some(mut cursor) = table(stbl, *b"co64")? {
        let entries = cursor.u32()?;
        (0..entries).map(|_| cursor.u64()).collect()
    } else {
        Err(invalid("A track has no chunk offsets."))
    }
}

fn chunk_runs(stbl: &[u8]) -> io::Result<Vec<(usize, usize)>> {
    let mut runs = Vec::new();
    if let Some(mut cursor) = table(stbl, *b"stsc")? {
        let entries = cursor.u32()?;
        for _ in 0..entries {
            let first = cursor.u32()?;
            let per_chunk = cursor.u32()?;
            cursor.u32()?;
            runs.push((
                saturate::<usize, _>(first.max(1)),
                saturate::<usize, _>(per_chunk),
            ));
        }
    }
    Ok(runs)
}

pub(super) fn sample_table(stbl: &[u8]) -> io::Result<Vec<SampleRef>> {
    let sizes = sample_sizes(stbl)?;
    let sample_count = sizes.len();
    let durations = sample_durations(stbl, sample_count)?;
    let offsets = composition_offsets(stbl, sample_count)?;
    let keyframes = keyframe_flags(stbl, sample_count)?;
    let chunk_offsets = chunk_offsets(stbl)?;
    let runs = chunk_runs(stbl)?;

    let mut samples = Vec::with_capacity(sample_count);
    let mut dts: i64 = 0;
    let mut run = 0;
    for (chunk, &chunk_offset) in chunk_offsets.iter().enumerate() {
        let number = chunk + 1;
        while run + 1 < runs.len() && runs[run + 1].0 <= number {
            run += 1;
        }
        let per_chunk = runs.get(run).map_or(0, |entry| entry.1);
        let mut offset = chunk_offset;
        for _ in 0..per_chunk {
            let idx = samples.len();
            if idx == sample_count {
                break;
            }
            samples.push(SampleRef {
                offset,
                size: sizes[idx],
                dts,
                pts: dts + offsets[idx],
                duration: durations[idx],
                keyframe: keyframes[idx],
            });
            offset += u64::from(sizes[idx]);
            dts += i64::from(durations[idx]);
        }
    }
    if samples.len() < sample_count {
        return Err(invalid(
            "The chunk table in this file doesn't cover every sample.",
        ));
    }
    Ok(samples)
}

fn sample_sizes(stbl: &[u8]) -> io::Result<Vec<u32>> {
    if let Some(mut cursor) = table(stbl, *b"stsz")? {
        let fixed = cursor.u32()?;
        let count = saturate::<usize, _>(cursor.u32()?);
        if fixed != 0 {
            return Ok(vec![fixed; count]);
        }
        return (0..count).map(|_| cursor.u32()).collect();
    }
    if let Some(mut cursor) = table(stbl, *b"stz2")? {
        cursor.u24()?;
        let field = cursor.u8()?;
        let count = saturate::<usize, _>(cursor.u32()?);
        let mut sizes = Vec::with_capacity(count);
        match field {
            4 => {
                for _ in 0..count.div_ceil(2) {
                    let byte = u32::from(cursor.u8()?);
                    sizes.push(byte >> 4);
                    sizes.push(byte & 0xf);
                }
                sizes.truncate(count);
            }
            8 => {
                for _ in 0..count {
                    sizes.push(u32::from(cursor.u8()?));
                }
            }
            16 => {
                for _ in 0..count {
                    sizes.push(u32::from(cursor.u16()?));
                }
            }
            _ => {
                return Err(invalid(
                    "A track has a sample size table that can't be read.",
                ));
            }
        }
        return Ok(sizes);
    }
    Err(invalid("A track has no sample sizes."))
}
