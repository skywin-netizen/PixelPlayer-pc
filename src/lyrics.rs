// Embedded / sidecar lyrics, with LRC timestamp parsing.

use lofty::prelude::*;
use lofty::tag::ItemKey;
use std::path::Path;

#[derive(Clone, Debug)]
pub struct LyricLine {
    pub time: Option<f64>,
    pub text: String,
}

#[derive(Clone, Debug, Default)]
pub struct LyricsDoc {
    pub lines: Vec<LyricLine>,
    pub synced: bool,
    pub source: &'static str,
}

impl LyricsDoc {
    /// Index of the active line for a playback position (last line whose time <= t).
    pub fn active(&self, t: f64) -> Option<usize> {
        if !self.synced {
            return None;
        }
        let mut idx = None;
        for (i, l) in self.lines.iter().enumerate() {
            match l.time {
                Some(ts) if ts <= t + 0.05 => idx = Some(i),
                _ => {}
            }
        }
        idx
    }
}

fn parse_timestamp(tok: &str) -> Option<f64> {
    let mut parts = tok.split(':');
    let m: f64 = parts.next()?.trim().parse().ok()?;
    let rest = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let (s, frac) = if let Some((sec, centi)) = rest.split_once('.') {
        let sec: f64 = sec.parse().ok()?;
        let centi = centi.trim();
        let f: f64 = if centi.is_empty() {
            0.0
        } else {
            let v: f64 = centi.parse().ok()?;
            v / 10f64.powi(centi.len() as i32)
        };
        (sec, f)
    } else {
        (rest.parse().ok()?, 0.0)
    };
    Some(m * 60.0 + s + frac)
}

fn strip_word_tags(s: &str) -> String {
    // Enhanced LRC word timestamps <mm:ss.xx> are removed, keeping the words.
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

pub fn parse_lrc(raw: &str) -> LyricsDoc {
    let mut offset_ms: f64 = 0.0;
    let mut lines: Vec<LyricLine> = Vec::new();
    let mut plain: Vec<String> = Vec::new();

    for raw_line in raw.lines() {
        let line = raw_line.trim_end_matches('\r').trim();
        if line.is_empty() {
            continue;
        }
        let mut rest = line;
        let mut times: Vec<f64> = Vec::new();
        loop {
            let r = rest.trim_start();
            if !r.starts_with('[') {
                rest = r;
                break;
            }
            let Some(end) = r.find(']') else { break };
            let tok = &r[1..end];
            let lower = tok.to_ascii_lowercase();
            if let Some(v) = lower.strip_prefix("offset:") {
                if let Ok(ms) = v.trim().parse::<f64>() {
                    offset_ms = ms;
                }
                rest = &r[end + 1..];
                continue;
            }
            match parse_timestamp(tok) {
                Some(t) => {
                    times.push(t);
                    rest = &r[end + 1..];
                }
                None => break,
            }
        }
        let text = strip_word_tags(rest.trim());
        if times.is_empty() {
            if !text.is_empty() {
                plain.push(text);
            }
        } else {
            let tag_present = text.starts_with('['); // metadata like [ar:...] reached here only if malformed
            if text.is_empty() {
                continue;
            }
            if tag_present {
                continue;
            }
            for t in times {
                lines.push(LyricLine {
                    time: Some(t),
                    text: text.clone(),
                });
            }
        }
    }

    if !lines.is_empty() {
        let off = offset_ms / 1000.0;
        for l in &mut lines {
            if let Some(t) = &mut l.time {
                *t = (*t - off).max(0.0);
            }
        }
        lines.sort_by(|a, b| a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal));
        LyricsDoc {
            lines,
            synced: true,
            source: "LRC",
        }
    } else {
        LyricsDoc {
            lines: plain
                .into_iter()
                .map(|text| LyricLine { time: None, text })
                .collect(),
            synced: false,
            source: "TEXT",
        }
    }
}

fn embedded_lyrics(path: &Path) -> Option<String> {
    // Content first, same as library scanning: tolerate a wrong extension.
    let probe = lofty::probe::Probe::open(path).ok()?.guess_file_type().ok()?;
    let tagged = probe.read().ok()?;
    for tag in tagged.tags() {
        if let Some(s) = tag.get_string(&ItemKey::Lyrics) {
            let s = s.trim();
            if !s.is_empty() {
                return Some(s.to_owned());
            }
        }
    }
    None
}

pub fn load_for(path: &Path) -> Option<LyricsDoc> {
    // Sidecar .lrc next to the audio file wins (freshest, user editable).
    let lrc = path.with_extension("lrc");
    if let Ok(raw) = std::fs::read_to_string(&lrc) {
        let doc = parse_lrc(&raw);
        if !doc.lines.is_empty() {
            return Some(LyricsDoc {
                source: "LRC file",
                ..doc
            });
        }
    }
    if let Some(raw) = embedded_lyrics(path) {
        let doc = if raw.contains('[') || raw.contains('<') {
            parse_lrc(&raw)
        } else {
            LyricsDoc {
                lines: raw
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(|l| LyricLine {
                        time: None,
                        text: l.trim().to_owned(),
                    })
                    .collect(),
                synced: false,
                source: "Embedded",
            }
        };
        if !doc.lines.is_empty() {
            return Some(LyricsDoc {
                source: "Embedded",
                ..doc
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lrc_parsing() {
        let raw = "[ar:Someone]\n[offset:100]\n[00:01.50]First line\n[00:05.25][00:10.00]Repeated\n[00:07.00]Middle\n";
        let doc = parse_lrc(raw);
        assert!(doc.synced);
        assert_eq!(doc.lines.len(), 4);
        assert_eq!(doc.lines[0].text, "First line");
        assert!((doc.lines[0].time.unwrap() - 1.4).abs() < 1e-6);
        assert_eq!(doc.lines[1].text, "Repeated");
        assert_eq!(doc.lines[2].text, "Middle");
        assert_eq!(doc.lines[3].text, "Repeated");
        assert_eq!(doc.active(0.0), None);
        assert_eq!(doc.active(5.2), Some(1));
        assert_eq!(doc.active(100.0), Some(3));
    }

    #[test]
    fn plain_text_is_static() {
        let doc = parse_lrc("line one\n\nline two\n");
        assert!(!doc.synced);
        assert_eq!(doc.lines.len(), 2);
    }
}
