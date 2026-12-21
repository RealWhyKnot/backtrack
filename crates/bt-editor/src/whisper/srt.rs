use bt_num::float_to_int;

use super::transcribe::Line;

fn stamp(secs: f64) -> String {
    let ms: u64 = float_to_int((secs.max(0.0) * 1000.0).round());
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

pub fn to_srt(lines: &[Line]) -> String {
    let mut cues = Vec::new();
    for line in lines {
        let text: Vec<&str> = line
            .text
            .lines()
            .map(str::trim)
            .filter(|text_line| !text_line.is_empty())
            .collect();
        if text.is_empty() || line.end <= line.start {
            continue;
        }
        cues.push(format!(
            "{}\r\n{} --> {}\r\n{}\r\n\r\n",
            cues.len() + 1,
            stamp(line.start),
            stamp(line.end),
            text.join("\r\n")
        ));
    }
    cues.concat()
}
