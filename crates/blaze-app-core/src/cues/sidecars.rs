//! Timed plain text for the standalone formats that don't use --> blocks.
//! Embedded ASS takes a different route. Its packet timestamps and envelope
//! come from the demuxer, not a script's Events table.

use super::{parse_timestamp, strip_markup, Duration, SubtitleCue};

fn push(out: &mut Vec<SubtitleCue>, start: Duration, end: Duration, text: &str) {
    let lines: Vec<_> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect();
    if !lines.is_empty() {
        out.push(SubtitleCue {
            start,
            end,
            lines,
            forced: false,
            source_order: out.len(),
        });
    }
}

pub(super) fn ass(text: &str) -> Vec<SubtitleCue> {
    // SSA v4 and ASS v4+ both put Start, End and Text at 1, 2 and 9.
    // A declared Format overrides this. Text is the last column and may
    // contain arbitrarily many commas.
    let mut columns = Some((1, 2, 9));
    let mut events = true; // also accept bare Dialogue rows
    let mut out = Vec::new();
    for line in text.split(['\r', '\n']).map(str::trim) {
        if line.starts_with('[') {
            events = line.eq_ignore_ascii_case("[events]");
            continue;
        }
        if !events {
            continue;
        }
        let Some((kind, body)) = line.split_once(':') else {
            continue;
        };
        if kind.trim().eq_ignore_ascii_case("format") {
            let index = |key: &str| {
                body.split(',')
                    .take(64)
                    .position(|s| s.trim().eq_ignore_ascii_case(key))
            };
            columns = index("start")
                .zip(index("end"))
                .zip(index("text"))
                .filter(|((s, e), t)| s < t && e < t)
                .map(|((s, e), t)| (s, e, t));
            continue;
        }
        if !kind.trim().eq_ignore_ascii_case("dialogue") {
            continue;
        }
        let Some((s, e, t)) = columns else { continue };
        let fields: Vec<_> = body.splitn(t + 1, ',').collect();
        let Some(payload) = fields.get(t) else {
            continue;
        };
        let (Some(start), Some(end)) = (parse_timestamp(fields[s]), parse_timestamp(fields[e]))
        else {
            continue;
        };
        // Strip drawing mode across the *whole* dialogue before splitting
        // lines, otherwise a break in a vector path leaks coordinates.
        let plain = strip_markup(&blaze_decode::text_cue::unescape_ass_breaks(payload));
        push(&mut out, start, end, &plain);
    }
    out
}

pub(super) fn microdvd(text: &str, video_fps: Option<f64>) -> Vec<SubtitleCue> {
    // A binary VobSub payload also uses .sub. Never interpret it as dialogue.
    if text.contains('\0') {
        return Vec::new();
    }
    let mut out = Vec::new();
    let valid = |n: &f64| (1.0..=1000.0).contains(n);
    let mut fps = video_fps.filter(valid).unwrap_or(25.);
    for line in text.lines() {
        let Some((a, rest)) = line
            .trim()
            .strip_prefix('{')
            .and_then(|s| s.split_once('}'))
        else {
            continue;
        };
        let Some((b, body)) = rest.strip_prefix('{').and_then(|s| s.split_once('}')) else {
            continue;
        };
        let Ok(first) = a.parse::<u32>() else {
            continue;
        };
        let last = if b.is_empty() {
            0
        } else if let Ok(n) = b.parse::<u32>() {
            n
        } else {
            continue;
        };
        if out.is_empty() && first <= 1 && first == last {
            if let Some(rate) = body
                .trim()
                .replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(valid)
            {
                fps = rate;
                continue;
            }
        }
        let mut plain = String::new();
        for mut part in body.split('|') {
            while let Some((tag, tail)) = part.strip_prefix('{').and_then(|s| s.split_once('}')) {
                if !tag.contains(':') {
                    break;
                }
                part = tail;
            }
            plain.push_str(&strip_markup(part));
            plain.push('\n');
        }
        let at = |frame| Duration::from_secs_f64(f64::from(frame) / fps);
        push(&mut out, at(first), at(last), &plain);
    }
    out
}

// SAMI is loose HTML. Read just the attributes we need, accepting
// case-insensitive names, optional quotes and spaces around '='.
fn attribute<'a>(mut attrs: &'a str, key: &str) -> Option<&'a str> {
    while !attrs.is_empty() {
        attrs = attrs.trim_start();
        let end = attrs
            .find(|c: char| c == '=' || c.is_whitespace())
            .unwrap_or(attrs.len());
        let name = &attrs[..end];
        attrs = attrs[end..].trim_start();
        let Some(value) = attrs.strip_prefix('=') else {
            continue;
        };
        let value = value.trim_start();
        let (v, rest) = if let Some(q @ ('\'' | '"')) = value.chars().next() {
            value[1..].split_once(q)?
        } else {
            value.split_once(char::is_whitespace).unwrap_or((value, ""))
        };
        if name.eq_ignore_ascii_case(key) {
            return Some(v);
        }
        attrs = rest;
    }
    None
}

pub(super) fn sami(text: &str) -> Vec<SubtitleCue> {
    let mut out = Vec::new();
    let mut start = None;
    let mut body = String::new();
    let mut selected = None;
    let mut show = true;
    for chunk in text.split('<').skip(1) {
        let Some((tag, content)) = chunk.split_once('>') else {
            continue;
        };
        let tag = tag.trim().trim_end_matches('/');
        let (name, attrs) = tag.split_once(char::is_whitespace).unwrap_or((tag, ""));
        if name.eq_ignore_ascii_case("sync") {
            let Some(ms) = attribute(attrs, "start").and_then(|v| v.parse::<u64>().ok()) else {
                continue;
            };
            let at = Duration::from_millis(ms);
            // Even an empty &nbsp; sync ends the preceding cue.
            if let Some(previous) = start.replace(at) {
                push(&mut out, previous, at, &strip_markup(&body));
                body.clear();
            }
            show = true;
        } else if start.is_none() {
            continue;
        } else if name.eq_ignore_ascii_case("p") {
            // Multiple P classes at a time are translations. Follow one
            // consistently rather than stacking every language.
            show = attribute(attrs, "class").is_none_or(|class| {
                let wanted = selected.get_or_insert(class);
                wanted.eq_ignore_ascii_case(class)
            });
            if show {
                body.push('\n');
            }
        } else if name.eq_ignore_ascii_case("br") && show {
            body.push('\n');
        } else if name.starts_with('!')
            || name.eq_ignore_ascii_case("/body")
            || name.eq_ignore_ascii_case("/sami")
        {
            continue;
        }
        if show {
            for c in content.chars() {
                body.push(if c.is_whitespace() { ' ' } else { c });
            }
        }
    }
    if let Some(last) = start {
        push(&mut out, last, Duration::ZERO, &strip_markup(&body));
    }
    out
}
