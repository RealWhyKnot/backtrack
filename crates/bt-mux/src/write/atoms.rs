use bt_core::media::{AudioConfig, StreamKind, VideoCodec, VideoConfig};
use bt_num::{float_to_int, int_to_f64, saturate};

use super::{Built, MATRIX};
use crate::boxes::{FourCc, Out};
use crate::plan::{Plan, TrackPlan};

pub(super) fn ftyp(out: &mut Out, plan: &Plan) {
    let mut brands: Vec<FourCc> = vec![*b"isom", *b"iso2"];
    for track_plan in &plan.tracks {
        if let StreamKind::Video(video) = &track_plan.track.kind {
            let brand = match video.codec {
                VideoCodec::H264 => *b"avc1",
                VideoCodec::Hevc => *b"iso6",
                VideoCodec::Av1 => *b"av01",
            };
            if !brands.contains(&brand) {
                brands.push(brand);
            }
        }
    }
    brands.push(*b"mp41");
    out.boxed(*b"ftyp", |inner| {
        inner.bytes(b"isom");
        inner.u32(0x200);
        for brand in &brands {
            inner.bytes(brand);
        }
    });
}

fn descriptor(out: &mut Out, tag: u8, body: &[u8]) {
    let len = saturate::<u32, _>(body.len());
    out.u8(tag);
    out.u8(0x80 | saturate::<u8, _>((len >> 21) & 0x7f));
    out.u8(0x80 | saturate::<u8, _>((len >> 14) & 0x7f));
    out.u8(0x80 | saturate::<u8, _>((len >> 7) & 0x7f));
    out.u8(saturate::<u8, _>(len & 0x7f));
    out.bytes(body);
}

fn esds(out: &mut Out, audio: &AudioConfig, built: &Built, seconds: f64) {
    let measured = if seconds > 0.0 {
        float_to_int::<u32, _>(int_to_f64(built.total_bytes) * 8.0 / seconds)
    } else {
        0
    };
    let avg = if audio.bitrate > 0 {
        audio.bitrate
    } else {
        measured
    };
    let mut dsi = Out::default();
    descriptor(&mut dsi, 5, &audio.codec_private);
    let mut config = Out::default();
    config.u8(0x40);
    config.u8(0x15);
    config.u24(built.max_size.min(0xff_ffff));
    config.u32(measured.max(avg));
    config.u32(avg);
    config.bytes(&dsi.buf);
    let mut es = Out::default();
    es.u16(0);
    es.u8(0);
    descriptor(&mut es, 4, &config.buf);
    descriptor(&mut es, 6, &[2]);
    out.full(*b"esds", 0, 0, |inner| descriptor(inner, 3, &es.buf));
}

fn video_entry(out: &mut Out, video: &VideoConfig) {
    let (kind, config): (&FourCc, &FourCc) = match video.codec {
        VideoCodec::H264 => (b"avc1", b"avcC"),
        VideoCodec::Hevc => (b"hvc1", b"hvcC"),
        VideoCodec::Av1 => (b"av01", b"av1C"),
    };
    out.boxed(*kind, |inner| {
        inner.zeros(6);
        inner.u16(1);
        inner.u16(0);
        inner.u16(0);
        inner.zeros(12);
        inner.u16(saturate::<u16, _>(video.width.min(0xffff)));
        inner.u16(saturate::<u16, _>(video.height.min(0xffff)));
        inner.u32(0x0048_0000);
        inner.u32(0x0048_0000);
        inner.u32(0);
        inner.u16(1);
        inner.zeros(32);
        inner.u16(0x18);
        inner.i16(-1);
        inner.boxed(*config, |cfg| cfg.bytes(&video.codec_private));
    });
}

fn entry_rate(mut rate: u32) -> u32 {
    while rate > 0xffff {
        rate /= 2;
    }
    rate
}

fn audio_entry(out: &mut Out, audio: &AudioConfig, built: &Built, seconds: f64) {
    out.boxed(*b"mp4a", |inner| {
        inner.zeros(6);
        inner.u16(1);
        inner.zeros(8);
        inner.u16(audio.channels);
        inner.u16(16);
        inner.u16(0);
        inner.u16(0);
        inner.u32(entry_rate(audio.sample_rate) << 16);
        esds(inner, audio, built, seconds);
    });
}

fn name_box(out: &mut Out, kind: FourCc, name: &str) {
    out.boxed(kind, |inner| inner.bytes(name.as_bytes()));
}

fn trak(out: &mut Out, track_plan: &TrackPlan, built: &Built, base: u64, co64: bool) {
    let label = track_plan.track.role.label();
    out.boxed(*b"trak", |inner| {
        tkhd(inner, track_plan, built);
        edts(inner, built);
        mdia(inner, track_plan, built, base, co64);
        inner.boxed(*b"udta", |udta| {
            name_box(udta, *b"name", label);
        });
    });
}

fn tkhd(out: &mut Out, track_plan: &TrackPlan, built: &Built) {
    let long = built.movie_duration > u64::from(u32::MAX);
    out.full(
        *b"tkhd",
        u8::from(long),
        if built.enabled { 3 } else { 2 },
        |inner| {
            if long {
                inner.u64(0);
                inner.u64(0);
                inner.u32(built.id);
                inner.u32(0);
                inner.u64(built.movie_duration);
            } else {
                inner.u32(0);
                inner.u32(0);
                inner.u32(built.id);
                inner.u32(0);
                inner.u32(saturate::<u32, _>(built.movie_duration));
            }
            inner.zeros(8);
            inner.i16(0);
            inner.i16(built.alternate_group);
            inner.u16(if track_plan.track.is_video() {
                0
            } else {
                0x0100
            });
            inner.u16(0);
            for coeff in MATRIX {
                inner.u32(coeff);
            }
            match &track_plan.track.kind {
                StreamKind::Video(video) => {
                    inner.u32(video.width << 16);
                    inner.u32(video.height << 16);
                }
                StreamKind::Audio(_) => {
                    inner.u32(0);
                    inner.u32(0);
                }
            }
        },
    );
}

fn edts(out: &mut Out, built: &Built) {
    out.boxed(*b"edts", |inner| {
        let long = built.edits.iter().any(|&(duration, media_time)| {
            duration > u64::from(u32::MAX) || media_time > i64::from(i32::MAX)
        });
        inner.full(*b"elst", u8::from(long), 0, |elst| {
            elst.u32(saturate::<u32, _>(built.edits.len()));
            for &(duration, media_time) in &built.edits {
                if long {
                    elst.u64(duration);
                    elst.i64(media_time);
                } else {
                    elst.u32(saturate::<u32, _>(duration));
                    elst.i32(saturate::<i32, _>(media_time));
                }
                elst.u16(1);
                elst.u16(0);
            }
        });
    });
}

fn mdia(out: &mut Out, track_plan: &TrackPlan, built: &Built, base: u64, co64: bool) {
    let ts = track_plan.track.timescale();
    let seconds = int_to_f64(built.media_duration) / f64::from(ts);
    let label = track_plan.track.role.label();
    out.boxed(*b"mdia", |inner| {
        let long = built.media_duration > u64::from(u32::MAX);
        inner.full(*b"mdhd", u8::from(long), 0, |mdhd| {
            if long {
                mdhd.u64(0);
                mdhd.u64(0);
                mdhd.u32(ts);
                mdhd.u64(built.media_duration);
            } else {
                mdhd.u32(0);
                mdhd.u32(0);
                mdhd.u32(ts);
                mdhd.u32(saturate::<u32, _>(built.media_duration));
            }
            mdhd.u16(0x55c4);
            mdhd.u16(0);
        });
        inner.full(*b"hdlr", 0, 0, |hdlr| {
            hdlr.u32(0);
            hdlr.bytes(if track_plan.track.is_video() {
                b"vide"
            } else {
                b"soun"
            });
            hdlr.zeros(12);
            hdlr.bytes(label.as_bytes());
            hdlr.u8(0);
        });
        inner.boxed(*b"minf", |minf| {
            if track_plan.track.is_video() {
                minf.full(*b"vmhd", 0, 1, |vmhd| vmhd.zeros(8));
            } else {
                minf.full(*b"smhd", 0, 0, |smhd| smhd.zeros(4));
            }
            minf.boxed(*b"dinf", |dinf| {
                dinf.full(*b"dref", 0, 0, |dref| {
                    dref.u32(1);
                    dref.full(*b"url ", 0, 1, |_| {});
                });
            });
            minf.boxed(*b"stbl", |table_out| {
                stbl(table_out, track_plan, built, base, co64, seconds);
            });
        });
    });
}

fn stbl(out: &mut Out, track_plan: &TrackPlan, built: &Built, base: u64, co64: bool, seconds: f64) {
    out.full(*b"stsd", 0, 0, |stsd| {
        stsd.u32(1);
        match &track_plan.track.kind {
            StreamKind::Video(video) => video_entry(stsd, video),
            StreamKind::Audio(audio) => audio_entry(stsd, audio, built, seconds),
        }
    });
    out.full(*b"stts", 0, 0, |stts| {
        stts.u32(saturate::<u32, _>(built.stts.len()));
        for &(count, delta) in &built.stts {
            stts.u32(count);
            stts.u32(delta);
        }
    });
    if let Some((version, runs)) = &built.ctts {
        out.full(*b"ctts", *version, 0, |ctts| {
            ctts.u32(saturate::<u32, _>(runs.len()));
            for &(count, offset) in runs {
                ctts.u32(count);
                ctts.i32(offset);
            }
        });
    }
    if let Some(sync) = &built.stss {
        out.full(*b"stss", 0, 0, |stss| {
            stss.u32(saturate::<u32, _>(sync.len()));
            for &sample_num in sync {
                stss.u32(sample_num);
            }
        });
    }
    out.full(*b"stsc", 0, 0, |stsc| {
        let mut entries: Vec<(u32, u32)> = Vec::new();
        for (chunk_idx, &(_, count)) in built.chunks.iter().enumerate() {
            if entries.last().map(|entry| entry.1) != Some(count) {
                entries.push((saturate::<u32, _>(chunk_idx) + 1, count));
            }
        }
        stsc.u32(saturate::<u32, _>(entries.len()));
        for (first, count) in entries {
            stsc.u32(first);
            stsc.u32(count);
            stsc.u32(1);
        }
    });
    out.full(*b"stsz", 0, 0, |stsz| {
        let first = built.sizes.first().copied().unwrap_or(0);
        if built.sizes.iter().all(|&size| size == first) {
            stsz.u32(first);
            stsz.u32(saturate::<u32, _>(built.sizes.len()));
        } else {
            stsz.u32(0);
            stsz.u32(saturate::<u32, _>(built.sizes.len()));
            for &size in &built.sizes {
                stsz.u32(size);
            }
        }
    });
    if co64 {
        out.full(*b"co64", 0, 0, |co64_box| {
            co64_box.u32(saturate::<u32, _>(built.chunks.len()));
            for &(rel, _) in &built.chunks {
                co64_box.u64(base + rel);
            }
        });
    } else {
        out.full(*b"stco", 0, 0, |stco| {
            stco.u32(saturate::<u32, _>(built.chunks.len()));
            for &(rel, _) in &built.chunks {
                stco.u32(saturate::<u32, _>(base + rel));
            }
        });
    }
}

fn title_box(out: &mut Out, title: &str) {
    out.boxed(*b"udta", |udta| {
        udta.full(*b"meta", 0, 0, |meta| {
            meta.full(*b"hdlr", 0, 0, |hdlr| {
                hdlr.u32(0);
                hdlr.bytes(b"mdir");
                hdlr.bytes(b"appl");
                hdlr.zeros(8);
                hdlr.u8(0);
            });
            meta.boxed(*b"ilst", |ilst| {
                ilst.boxed(*b"\xa9nam", |nam| {
                    nam.boxed(*b"data", |data| {
                        data.u32(1);
                        data.u32(0);
                        data.bytes(title.as_bytes());
                    });
                });
            });
        });
    });
}

pub(super) fn moov(
    plan: &Plan,
    built: &[Built],
    base: u64,
    co64: bool,
    movie_ts: u32,
    title: Option<&str>,
) -> Vec<u8> {
    let mut out = Out::default();
    let duration = built
        .iter()
        .map(|entry| entry.movie_duration)
        .max()
        .unwrap_or(0);
    let next_id = built.iter().map(|entry| entry.id).max().unwrap_or(0) + 1;
    out.boxed(*b"moov", |inner| {
        let long = duration > u64::from(u32::MAX);
        inner.full(*b"mvhd", u8::from(long), 0, |mvhd| {
            if long {
                mvhd.u64(0);
                mvhd.u64(0);
                mvhd.u32(movie_ts);
                mvhd.u64(duration);
            } else {
                mvhd.u32(0);
                mvhd.u32(0);
                mvhd.u32(movie_ts);
                mvhd.u32(saturate::<u32, _>(duration));
            }
            mvhd.u32(0x0001_0000);
            mvhd.u16(0x0100);
            mvhd.zeros(10);
            for coeff in MATRIX {
                mvhd.u32(coeff);
            }
            mvhd.zeros(24);
            mvhd.u32(next_id);
        });
        for (track_plan, entry) in plan.tracks.iter().zip(built) {
            trak(inner, track_plan, entry, base, co64);
        }
        if let Some(title) = title.filter(|text| !text.is_empty()) {
            title_box(inner, title);
        }
    });
    out.buf
}
