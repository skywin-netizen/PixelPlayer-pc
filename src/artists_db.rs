// Built-in artist alias database: 400+ artists (global charts first, then niche / indie /
// electronic / Russian / K-pop / J-pop / Latin / Afrobeats / Indian) and the matching rules.
//
// A name matches when its normalized form equals any alias of an artist. Normalization folds:
// case, Latin diacritics, Cyrillic lookalikes, leet digits (0->o, 1->i, 3->e, 4->a, 5->s, 7->t,
// 8->b, 9->g, $->s, @->a, !->i, +->t) and drops all punctuation / spacing. So "p4stel_ghost",
// "PASTEL GHOST", "PastelGhost" and "Pastel Ghost (Official Video)" all land on "Pastel Ghost".

use std::collections::HashMap;
use std::sync::OnceLock;

const DATA: &str = concat!(
    include_str!("../assets/artists_1.txt"),
    "\n",
    include_str!("../assets/artists_2.txt"),
    "\n",
    include_str!("../assets/artists_3.txt")
);

/// Single-token keys that are ordinary words too; never auto-guessed from the start of a title
/// (they still resolve when they are the whole artist tag / filename artist field).
const WEAK_KEYS: &[&str] = &[
    "queen", "home", "muse", "bones", "future", "logic", "cher", "sting", "fisher", "rose",
    "treasure", "surfing", "salem", "justice", "alisa", "dora", "divine", "prince", "eve", "oasis",
    "eagles", "miguel", "camilo", "emilia", "offspring", "bastille", "alice", "v", "rm", "iu", "nf",
    "jid", "wos", "khea", "duki", "feid", "cuco", "tyla", "rema", "asake", "tems", "simi", "ckay",
    "shubh", "pritam", "ado", "lali", "tini", "tool", "korn", "pouya", "mareux",
];

/// Trailing words that streaming services / uploaders glue onto artist names.
const NOISE_SUFFIXES: &[&str] = &[
    "official", "vevo", "topic", "music", "tv", "channel", "band", "fan", "fanpage", "hq", "hd",
    "audio", "lyrics", "video", "musica", "real", "page", "officialpage", "world", "group",
];

struct Db {
    names: Vec<&'static str>,
    /// compact normalized alias key -> artist index (first artist in the file wins)
    exact: HashMap<String, usize>,
    /// every key per artist, kept for tests / diagnostics of conflicts
    keys: Vec<Vec<String>>,
    alias_count: usize,
}

/// Fold one character: lowercase, strip Latin diacritics, map Cyrillic lookalikes and leet digits.
fn fold_char(c: char) -> char {
    let l = c.to_lowercase().next().unwrap_or(c);
    match l {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' | 'ĉ' | 'ċ' => 'c',
        'ď' | 'đ' | 'ð' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
        'ĥ' | 'ħ' => 'h',
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
        'ĵ' => 'j',
        'ķ' => 'k',
        'ĺ' | 'ļ' | 'ľ' | 'ł' => 'l',
        'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => 'o',
        'ŕ' | 'ŗ' | 'ř' => 'r',
        'ś' | 'ŝ' | 'ş' | 'š' => 's',
        'ţ' | 'ť' | 'ŧ' => 't',
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
        'ŵ' => 'w',
        'ý' | 'ÿ' | 'ŷ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        // Cyrillic letters that look like Latin ones (mixed-script nicks)
        'а' => 'a',
        'е' | 'ё' => 'e',
        'о' => 'o',
        'р' => 'p',
        'с' => 'c',
        'у' => 'y',
        'х' => 'x',
        'к' => 'k',
        'м' => 'm',
        'т' => 't',
        'н' => 'h',
        'в' => 'b',
        'і' => 'i',
        'ј' => 'j',
        'ѕ' => 's',
        'ԁ' => 'd',
        'ԛ' => 'q',
        'ԝ' => 'w',
        'ӏ' => 'l',
        // leet
        '0' => 'o',
        '1' => 'i',
        '3' => 'e',
        '4' => 'a',
        '5' => 's',
        '7' => 't',
        '8' => 'b',
        '9' => 'g',
        '$' => 's',
        '@' => 'a',
        '!' => 'i',
        '+' => 't',
        _ => l,
    }
}

fn is_token_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '$' | '@' | '!' | '+')
}

fn norm_tokens(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in s.chars() {
        if is_token_char(c) {
            let f = fold_char(c);
            if f.is_alphanumeric() {
                cur.push(f);
            }
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn key_of(s: &str) -> String {
    norm_tokens(s).concat()
}

/// Tokens with byte spans in the original string: (normalized token, start, end).
fn spanned_tokens(s: &str) -> Vec<(String, usize, usize)> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut start = 0usize;
    for (i, c) in s.char_indices() {
        if is_token_char(c) {
            let f = fold_char(c);
            if f.is_alphanumeric() {
                if cur.is_empty() {
                    start = i;
                }
                cur.push(f);
            }
        } else if !cur.is_empty() {
            out.push((std::mem::take(&mut cur), start, i));
        }
    }
    if !cur.is_empty() {
        out.push((cur, start, s.len()));
    }
    out
}

fn db() -> &'static Db {
    static DB: OnceLock<Db> = OnceLock::new();
    DB.get_or_init(|| {
        let mut names: Vec<&'static str> = Vec::new();
        let mut exact: HashMap<String, usize> = HashMap::new();
        let mut keys: Vec<Vec<String>> = Vec::new();
        let mut alias_count = 0usize;
        for raw in DATA.lines() {
            let line = raw.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((name, rest)) = line.split_once("::") else { continue };
            let name = name.trim();
            if name.is_empty() {
                continue;
            }
            let idx = names.len();
            names.push(name);
            let mut own: Vec<String> = Vec::new();
            let mut push = |text: &str, own: &mut Vec<String>, alias_count: &mut usize| {
                let k = key_of(text);
                if k.is_empty() || own.contains(&k) {
                    return;
                }
                own.push(k.clone());
                *alias_count += 1;
                exact.entry(k).or_insert(idx);
            };
            push(name, &mut own, &mut alias_count);
            for alias in rest.split('|') {
                let alias = alias.trim();
                if !alias.is_empty() {
                    push(alias, &mut own, &mut alias_count);
                }
            }
            keys.push(own);
        }
        Db {
            names,
            exact,
            keys,
            alias_count,
        }
    })
}

pub fn artist_count() -> usize {
    db().names.len()
}
pub fn alias_total() -> usize {
    db().alias_count
}

pub fn canonical_name(index: usize) -> Option<&'static str> {
    db().names.get(index).copied()
}

/// Resolve a single artist name ("pastel_ghost", "TV GIRL (Official)", "T-Pain - Topic") to its
/// canonical spelling, or None when it is not in the database.
pub fn resolve_artist(name: &str) -> Option<&'static str> {
    let d = db();
    let mut work = name.trim().to_owned();
    if work.is_empty() {
        return None;
    }
    let mut attempts = 0;
    loop {
        attempts += 1;
        let k = key_of(&work);
        if let Some(&idx) = d.exact.get(&k) {
            return Some(d.names[idx]);
        }
        if attempts > 12 {
            return None;
        }
        // strip a trailing bracketed group: "Pastel Ghost (Official Video)"
        let t = work.trim_end();
        if t.ends_with(')') || t.ends_with(']') {
            let open = if t.ends_with(')') { '(' } else { '[' };
            if let Some(pos) = t.rfind(open) {
                if pos > 0 {
                    work = t[..pos].trim_end().to_owned();
                    continue;
                }
            }
        }
        // strip a trailing suffix word: "TV Girl VEVO", "T-Pain - Topic", "Mareux Official"
        let toks = norm_tokens(&work);
        if toks.len() > 1 {
            let last = toks.last().unwrap().as_str();
            if NOISE_SUFFIXES.contains(&last) || matches!(last, "official" | "topic" | "vevo") {
                // remove the last token (plus one trailing separator) from the original text
                let mut toks2 = spanned_tokens(&work);
                if let Some((_, start, _)) = toks2.pop() {
                    work = work[..start]
                        .trim_end_matches(|c: char| !c.is_alphanumeric())
                        .trim_end()
                        .to_owned();
                    if work.is_empty() {
                        return None;
                    }
                    continue;
                }
            }
        }
        return None;
    }
}

/// Canonicalize a full artist tag that may list collaborators:
/// "pastel ghost feat. Mareux" -> "Pastel Ghost, Mareux"; "TV GIRL" -> "TV Girl".
/// Returns the trimmed original when no part is recognized.
pub fn resolve_artist_field(field: &str) -> String {
    let orig = field.trim();
    if orig.is_empty() {
        return String::new();
    }
    if let Some(c) = resolve_artist(orig) {
        return c.to_owned();
    }
    // split on collaboration separators (case-insensitive)
    let lower = orig.to_lowercase();
    if lower.len() != orig.len() {
        return orig.to_owned();
    }
    const SEPS: &[&str] = &[
        " feat. ", " feat ", " featuring ", " ft. ", " ft ", " & ", " x ", " × ", " vs. ", " vs ",
        ", ", " / ",
    ];
    let mut cuts: Vec<(usize, usize)> = Vec::new();
    for sep in SEPS {
        let mut from = 0usize;
        while let Some(rel) = lower[from..].find(sep) {
            let pos = from + rel;
            cuts.push((pos, sep.len()));
            from = pos + sep.len();
        }
    }
    if cuts.is_empty() {
        return orig.to_owned();
    }
    cuts.sort();
    cuts.dedup_by(|a, b| a.0 == b.0);
    let mut pieces: Vec<String> = Vec::new();
    let mut cursor = 0usize;
    for (pos, len) in cuts {
        if pos < cursor {
            continue;
        }
        pieces.push(orig[cursor..pos].trim().to_owned());
        cursor = pos + len;
    }
    pieces.push(orig[cursor..].trim().to_owned());
    let mut any = false;
    let mut out: Vec<String> = Vec::new();
    for p in pieces {
        if p.is_empty() {
            continue;
        }
        let r = match resolve_artist(&p) {
            Some(c) => {
                any = true;
                c.to_owned()
            }
            None => p,
        };
        if out.last() != Some(&r) {
            out.push(r);
        }
    }
    if any {
        out.join(", ")
    } else {
        orig.to_owned()
    }
}

fn trim_rest(s: &str) -> &str {
    s.trim_start_matches(|c: char| {
        c.is_whitespace() || matches!(c, '-' | '–' | '—' | ':' | '|' | '•' | '~' | '/' | ',' | '.' | ')' | ']')
    })
    .trim()
}

/// Compare two names ignoring case, punctuation, spacing, leet and lookalike letters.
pub fn same_key(a: &str, b: &str) -> bool {
    key_of(a) == key_of(b)
}

/// If `text` starts with a known artist name, only when the artist is already established
/// (tag or cross-checked), return the rest with the separator trimmed. Single-token weak or
/// short nicknames (WEAK_KEYS / under 5 chars) need an explicit separator after them
/// (`Mareux - After Dark`), otherwise `Eve of Destruction` would lose its title.
pub fn strip_known_prefix(text: &str, artist: &str) -> Option<String> {
    let want = key_of(artist);
    if want.is_empty() {
        return None;
    }
    let toks = spanned_tokens(text);
    if toks.len() < 2 {
        return None;
    }
    let mut key = String::new();
    for n in 1..=toks.len().saturating_sub(1).min(8) {
        key.push_str(&toks[n - 1].0);
        if key.len() > want.len() {
            break;
        }
        if key != want {
            continue;
        }
        let end = toks[n - 1].2;
        let tail = &text[end..];
        if n == 1 && (want.chars().count() < 5 || WEAK_KEYS.contains(&want.as_str())) {
            let has_sep = tail
                .trim_start()
                .starts_with(|c: char| matches!(c, '-' | '–' | '—' | ':' | '|' | '•' | '~' | '/' | ','));
            if !has_sep {
                return None;
            }
        }
        let rest = trim_rest(tail);
        if rest.is_empty() {
            return None;
        }
        return Some(rest.to_owned());
    }
    None
}

pub struct TitleMatch {
    pub artist: &'static str,
    /// Text left after the artist name / separator.
    pub rest: String,
}

/// Look for a known artist name at the start of a title / file stem
/// ("T-Pain Buy U a Drank" -> T-Pain + "Buy U a Drank", "pastel ghost iris" -> Pastel Ghost + "iris").
/// Single-token names need 5+ characters and must not be common words (WEAK_KEYS).
pub fn detect_in_title(text: &str) -> Option<TitleMatch> {
    let d = db();
    let toks = spanned_tokens(text);
    if toks.len() < 2 {
        return None;
    }
    let max_n = toks.len().min(5);
    let mut best: Option<(usize, &'static str, usize)> = None; // (tokens used, artist, end byte)
    let mut key = String::new();
    for n in 1..=max_n {
        key.push_str(&toks[n - 1].0);
        if n == 1 && key.is_empty() {
            continue;
        }
        if let Some(&idx) = d.exact.get(&key) {
            let strong = n >= 2
                || (key.chars().count() >= 5 && !WEAK_KEYS.contains(&key.as_str()));
            if strong {
                best = Some((n, d.names[idx], toks[n - 1].2));
            }
        }
    }
    let (_, artist, end) = best?;
    let rest = trim_rest(&text[end..]);
    if rest.is_empty() {
        return None;
    }
    Some(TitleMatch {
        artist,
        rest: rest.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn db_size_is_300_plus() {
        let n = artist_count();
        let a = alias_total();
        assert!(n >= 300, "artist db too small: {n}");
        assert!(a >= 800, "alias total too small: {a}");
    }

    #[test]
    fn no_conflicting_alias_keys() {
        let d = db();
        let mut owner: HashMap<&str, &str> = HashMap::new();
        let mut conflicts: Vec<String> = Vec::new();
        for (i, name) in d.names.iter().enumerate() {
            for k in &d.keys[i] {
                if let Some(prev) = owner.get(k.as_str()) {
                    if prev != name {
                        conflicts.push(format!("{k:?}: {prev} vs {name}"));
                    }
                } else {
                    owner.insert(k.as_str(), name);
                }
            }
        }
        assert!(conflicts.is_empty(), "alias conflicts:\n{}", conflicts.join("\n"));
    }

    #[test]
    fn resolves_variations_of_names() {
        let cases: &[(&str, &str)] = &[
            ("lumi athena", "Lumi Athena"),
            ("Lumi_Athena", "Lumi Athena"),
            ("lumi athena official", "Lumi Athena"),
            ("LumiAthena (Official Video)", "Lumi Athena"),
            ("lumi 4thena", "Lumi Athena"),
            ("pastel ghost", "Pastel Ghost"),
            ("pastel_ghost", "Pastel Ghost"),
            ("PASTEL GHOST", "Pastel Ghost"),
            ("p4stel gh0st", "Pastel Ghost"),
            ("PastelGhost - Topic", "Pastel Ghost"),
            ("TV GIRL", "TV Girl"),
            ("tvgirl", "TV Girl"),
            ("T-Pain", "T-Pain"),
            ("t pain", "T-Pain"),
            ("A$AP Rocky", "A$AP Rocky"),
            ("asap rocky", "A$AP Rocky"),
            ("A$AP R0cky", "A$AP Rocky"),
            ("$uicideboy$", "$uicideboy$"),
            ("suicideboys", "$uicideboy$"),
            ("Tyler The Creator", "Tyler, The Creator"),
            ("the weeknd", "The Weeknd"),
            ("WEEKND", "The Weeknd"),
            ("$uicideboy$", "$uicideboy$"),
            ("kanye", "Kanye West"),
            ("Ye", "Kanye West"),
            ("p!nk", "P!nk"),
            ("молчат дома", "Molchat Doma"),
            ("КИНО", "Кино"),
            ("kino", "Кино"),
            ("макс корж", "Макс Корж"),
            ("maxkorzh", "Макс Корж"),
            ("моргенштерн", "Моргенштерн"),
            ("morgenshtern", "Моргенштерн"),
        ];
        for (input, want) in cases {
            assert_eq!(resolve_artist(input), Some(*want), "input {input:?}");
        }
    }

    #[test]
    fn canonicalizes_collaborations() {
        assert_eq!(resolve_artist_field("pastel ghost feat. Mareux"), "Pastel Ghost, Mareux");
        assert_eq!(resolve_artist_field("TV GIRL & lumi athena"), "TV Girl, Lumi Athena");
        assert_eq!(resolve_artist_field("Some Local Band"), "Some Local Band");
        assert_eq!(resolve_artist_field("pastel ghost, pastel ghost"), "Pastel Ghost");
    }

    #[test]
    fn strips_known_artist_prefix_from_titles() {
        assert_eq!(strip_known_prefix("Pastel Ghost - iris", "Pastel Ghost").as_deref(), Some("iris"));
        assert_eq!(strip_known_prefix("Pastel Ghost iris", "Pastel Ghost").as_deref(), Some("iris"));
        assert_eq!(strip_known_prefix("T-Pain - Buy U a Drank", "T-Pain").as_deref(), Some("Buy U a Drank"));
        assert_eq!(strip_known_prefix("Mareux - After Dark", "Mareux").as_deref(), Some("After Dark"));
        // weak short names only with an explicit separator; the plain word stays in the title
        assert!(strip_known_prefix("Eve of Destruction", "Eve").is_none());
        assert_eq!(strip_known_prefix("Queen - Bohemian Rhapsody", "Queen").as_deref(), Some("Bohemian Rhapsody"));
        // a canonical name with a comma is matched whole before collaboration splitting
        assert_eq!(
            strip_known_prefix("Tyler, The Creator - EARFQUAKE", "Tyler, The Creator").as_deref(),
            Some("EARFQUAKE")
        );
        assert!(strip_known_prefix("iris", "Pastel Ghost").is_none());
        assert!(same_key("p4stel_gh0st", "Pastel Ghost"));
    }

    #[test]
    fn detects_artist_prefix_in_titles() {
        let m = detect_in_title("T-Pain Buy U a Drank").unwrap();
        assert_eq!(m.artist, "T-Pain");
        assert_eq!(m.rest, "Buy U a Drank");
        let m = detect_in_title("pastel ghost iris").unwrap();
        assert_eq!(m.artist, "Pastel Ghost");
        assert_eq!(m.rest, "iris");
        let m = detect_in_title("lumi athena go tell aunt rhody").unwrap();
        assert_eq!(m.artist, "Lumi Athena");
        assert_eq!(m.rest, "go tell aunt rhody");
        let m = detect_in_title("p4stel gh0st - midnight drive").unwrap();
        assert_eq!(m.artist, "Pastel Ghost");
        assert_eq!(m.rest, "midnight drive");
        let m = detect_in_title("макс корж небо поможет нам").unwrap();
        assert_eq!(m.artist, "Макс Корж");
        assert_eq!(m.rest, "небо поможет нам");
        // common words are not treated as artists just because a title starts with them
        assert!(detect_in_title("Home Sweet Home").is_none());
        assert!(detect_in_title("Queen of the Night").is_none());
        assert!(detect_in_title("just a title").is_none());
        // a title that consists only of the artist name is not split into two fields
        assert!(detect_in_title("Pastel Ghost").is_none());
    }
}
