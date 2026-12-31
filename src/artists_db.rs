// Built-in artist alias database: global charts first, then rock / metal / alternative /
// electronic / synthwave / vaporwave / phonk / hyperpop, Russian / post-Soviet, K-pop, J-pop,
// Latin, Afrobeats, Indian, European and country. Matching normalizes case, punctuation,
// spacing, diacritics, leet digits and Cyrillic lookalikes; the parsers below clean upload noise
// (Official Video, Lyrics, prod. by ...), find the artist on either side of separators and
// decide whether a name in the title should be stripped or replaces wrong metadata.

use std::collections::HashMap;
use std::sync::OnceLock;

const DATA: &str = concat!(
    include_str!("../assets/artists_1.txt"),
    "\n",
    include_str!("../assets/artists_2.txt"),
    "\n",
    include_str!("../assets/artists_3.txt"),
    "\n",
    include_str!("../assets/artists_4.txt"),
    "\n",
    include_str!("../assets/artists_5.txt"),
    "\n",
    include_str!("../assets/artists_6.txt"),
    "\n",
    include_str!("../assets/artists_7.txt")
);

/// Single-token keys that are ordinary words too; never auto-guessed from the start of a title
/// (they still resolve when they are the whole artist tag / filename artist field). Single-token
/// names shorter than 5 characters are always treated as weak for glued prefixes.
const WEAK_KEYS: &[&str] = &[
    "queen", "home", "muse", "bones", "future", "logic", "cher", "sting", "fisher", "rose",
    "treasure", "surfing", "salem", "justice", "alisa", "dora", "divine", "prince", "eve", "oasis",
    "eagles", "miguel", "camilo", "emilia", "offspring", "bastille", "alice", "v", "rm", "iu", "nf",
    "jid", "wos", "khea", "duki", "feid", "cuco", "tyla", "rema", "asake", "tems", "simi", "ckay",
    "shubh", "pritam", "ado", "lali", "tini", "tool", "korn", "pouya", "mareux",
    // artists whose single-word name is also an everyday English word
    "hole", "bush", "seal", "rush", "kiss", "yes", "air", "train", "cream", "blur", "pulp",
    "placebo", "genesis", "phoenix", "traffic", "free", "live", "bread", "wings", "america",
    "europe", "boston", "chicago", "kansas", "alabama", "texas", "eels", "sparks", "ghost",
    "flume", "salt", "sugar", "ride", "lush", "foals", "suede", "pavement", "duster", "sade",
    "toto", "poison", "scorpions", "heart", "swans", "pixies", "mew", "tortoise", "blondie",
    // single-word names that are also ordinary words / given names, from the expanded parts
    "nothing", "sleep", "shame", "squid", "blossoms", "currents", "camel", "college", "desire",
    "health", "palace", "crimes", "crumb", "grouper", "vacations", "wallows", "survivor", "journey",
    "foreigner", "extreme", "warrant", "cinderella", "tesla", "death", "basement", "travis", "grant",
    "graves", "lido", "friction", "dimension", "logistics", "sigma", "excision", "downlink", "calibre",
    "pharmacist", "gizmo", "glaring", "disclosure", "burial", "bonobo", "caribou", "sophie", "poppy",
    "erasure", "enigma", "twice", "winner", "highlight", "infinite", "secret", "rainbow", "april",
    "winter", "kingdom", "reason", "market", "master", "stress", "brandy", "monica", "tamia", "ciara",
    "ashanti", "aaliyah", "solange", "maria", "laura", "sandra", "sonia", "belinda", "lucero",
    "sakura", "karina", "madonna", "banks", "crush", "punch", "dean", "gummy", "chemistry", "exile",
    "generations", "turnstile", "tesseract", "volumes", "monuments", "intervals", "architects",
    "editors", "emperor", "immortal", "obituary", "carcass", "suffocation", "anathema", "mayhem",
    "venom", "crowbar", "clutch", "caravan", "boris", "baroness", "flavour", "alaska", "mirage",
    "alica", "classy", "boyfriend", "stellar", "bicep", "tomorrow", "answers", "blade", "messenger",
    // multi-word names that are also common phrases: weak for glued-prefix guesses too
    "theband", "thecure", "thecars", "thewho", "thedoors", "theknife", "thebangles", "thechicks",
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

/// Split a collaborator tag on its separators and canonicalize every piece the DB knows.
/// Returns (pieces, whether at least one piece was recognized).
fn field_pieces(field: &str) -> (Vec<String>, bool) {
    let orig = field.trim();
    if orig.is_empty() {
        return (Vec::new(), false);
    }
    if let Some(c) = resolve_artist(orig) {
        return (vec![c.to_owned()], true);
    }
    // split on collaboration separators (case-insensitive)
    let lower = orig.to_lowercase();
    if lower.len() != orig.len() {
        return (vec![orig.to_owned()], false);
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
        return (vec![orig.to_owned()], false);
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
    (out, any)
}

/// Canonicalize a full artist tag that may list collaborators:
/// "pastel ghost feat. Mareux" -> "Pastel Ghost, Mareux"; "TV GIRL" -> "TV Girl".
/// Returns the trimmed original when no part is recognized.
pub fn resolve_artist_field(field: &str) -> String {
    let orig = field.trim();
    let (pieces, any) = field_pieces(orig);
    if any {
        pieces.join(", ")
    } else {
        orig.to_owned()
    }
}

/// Same as `resolve_artist_field` but also reports whether the DB recognized any piece.
pub fn resolve_artist_field_checked(field: &str) -> (String, bool) {
    let orig = field.trim();
    let (pieces, any) = field_pieces(orig);
    if any {
        (pieces.join(", "), true)
    } else {
        (orig.to_owned(), false)
    }
}

/// Canonical collaborator names of a field (splits "A & B" / "A feat. B" into pieces).
pub fn artist_field_parts(field: &str) -> Vec<String> {
    let (pieces, _) = field_pieces(field);
    pieces
}

/// True when the tag field names this canonical artist (as the whole value or a collaborator).
pub fn field_has_artist(field: &str, canonical: &str) -> bool {
    if same_key(field, canonical) {
        return true;
    }
    artist_field_parts(field).iter().any(|p| same_key(p, canonical))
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
        if WEAK_KEYS.contains(&want.as_str()) || (n == 1 && want.chars().count() < 5) {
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
            let weak = WEAK_KEYS.contains(&key.as_str()) || (n == 1 && key.chars().count() < 5);
            if !weak {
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

// ───────────────────────── upload-noise cleanup + artist-in-title detection ─────────────────────

/// Words that make a bracketed / piped group pure upload noise: "(Official Video)", "[4K]",
/// "(Lyrics)", "(320 kbps)", "(Prod. by X)", "(Audio)" — removed from titles.
const NOISE_WORDS: &[&str] = &[
    "official", "video", "music", "audio", "lyrics", "lyric", "visualizer", "visualiser",
    "hd", "hq", "4k", "8k", "320", "128", "256", "kbps", "mp3", "wav", "flac", "clip", "mv",
    "m", "v", "vevo", "topic", "full", "with", "only", "color", "colour", "coded", "subtitles",
    "sub", "espanol", "español", "letra", "legendado", "traducao", "tradução", "paroles",
    "officiel", "videoclip", "oficial", "premiere", "премьера", "клип", "караоке", "текст",
    "песни", "слова", "auto", "generated", "youtube", "version", "explicit", "clean", "censored",
    "uncensored", "audio",
    // language / translation / reupload tags: "(English Translation)", "(Kan/Rom/Eng Lyrics)", "(Color Coded Lyrics)"
    "english", "translation", "translated", "translate", "romaji", "romanized", "romanization",
    "kanji", "korean", "japanese", "spanish", "russian", "french", "german", "deutsch", "francais",
    "italiano", "portugues", "polski", "turkish", "turkce", "arabic", "hindi", "subbed", "dubbed",
    "eng", "rom", "kan", "rus", "jpn", "kor", "esp", "por", "ita", "fra", "ger", "deu", "swe",
    "pol", "tur", "ara", "hin", "reupload", "reuploaded", "concept", "dance", "practice",
    "choreography", "behind", "scenes", "making", "of", "the", "a", "an", "and", "for",
];

/// Trailing decorations stripped from a title when they are not inside brackets.
const TRAILING_NOISE: &[&str] = &[
    "official music video", "official lyric video", "official visualiser", "official visualizer",
    "official audio", "official video", "official hd", "official 4k", "official",
    "music video", "lyric video", "lyrics video", "video clip", "clip officiel",
    "videoclip oficial", "videoclip", "with lyrics", "audio only", "video",
    "lyrics", "lyric", "visualizer", "visualiser", "audio", "hd", "hq", "4k", "8k", "m/v", "mv",
    "premiere", "премьера", "клип",
];

/// True when a bracketed group / pipe segment is upload noise rather than a version marker.
/// "(Official Video)", "(Lyrics)", "[4K]", "(Prod. by X)" are noise; "(Sped Up)", "(Slowed +
/// Reverb)", "(Remix)", "(Live)", "(feat. X)", "(Remastered 2011)" are kept.
pub fn is_noise_group(inner: &str) -> bool {
    let lower = inner.to_lowercase();
    let toks: Vec<&str> = lower
        .split(|c: char| !(c.is_alphanumeric()))
        .filter(|t| !t.is_empty())
        .collect();
    if toks.is_empty() {
        return true;
    }
    let first = toks[0];
    if first == "prod" || first == "produced" || first == "producer" {
        return true;
    }
    if matches!(first, "beat" | "mixed" | "mastered" | "recorded" | "engineered") && toks.contains(&"by") {
        return true;
    }
    toks.iter().all(|t| NOISE_WORDS.contains(t))
}

/// Strip a leading track number from a title: `01. `, `01) `, `[01] `, `(01) `, `01 - `.
fn strip_leading_track_no(s: &str) -> String {
    let b = s.as_bytes();
    if b.is_empty() {
        return s.to_owned();
    }
    if matches!(b[0], b'[' | b'(') {
        let close = if b[0] == b'[' { b']' } else { b')' };
        if let Some(rel) = b[1..].iter().position(|&x| x == close) {
            let end = rel + 1;
            let digits = s[1..end].trim();
            if !digits.is_empty() && digits.len() <= 3 && digits.bytes().all(|c| c.is_ascii_digit()) {
                let n: u32 = digits.parse().unwrap_or(0);
                let rest = s[end + 1..]
                    .trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '.' | ')' | ':' | '-' | '–' | '—'))
                    .trim();
                if n > 0 && !rest.is_empty() {
                    return rest.to_owned();
                }
            }
        }
        return s.to_owned();
    }
    let dlen = b.iter().take(4).take_while(|c| c.is_ascii_digit()).count();
    if dlen == 0 || dlen > 3 {
        return s.to_owned();
    }
    let tail = &s[dlen..];
    let rest = if let Some(r) = tail.strip_prefix('.').or_else(|| tail.strip_prefix(')')).or_else(|| tail.strip_prefix(':')) {
        r.trim()
    } else if let Some(r) = tail.strip_prefix(" - ").or_else(|| tail.strip_prefix(" – ")).or_else(|| tail.strip_prefix(" — ")) {
        r.trim()
    } else {
        return s.to_owned();
    };
    if rest.is_empty() {
        s.to_owned()
    } else {
        rest.to_owned()
    }
}

fn remove_noise_brackets(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    while i < b.len() {
        let c = b[i];
        if matches!(c, b'(' | b'[' | b'{') {
            let close = match c {
                b'(' => b')',
                b'[' => b']',
                _ => b'}',
            };
            if let Some(rel) = b[i + 1..].iter().position(|&x| x == close) {
                let j = i + 1 + rel;
                let inner = &s[i + 1..j];
                if is_noise_group(inner) {
                    i = j + 1;
                    continue;
                }
                out.push_str(&s[i..=j]);
                i = j + 1;
                continue;
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn strip_trailing_noise(s: &str) -> Option<String> {
    let trimmed = s.trim_end();
    let lower = trimmed.to_lowercase();
    if lower.len() != trimmed.len() {
        return None;
    }
    for phrase in TRAILING_NOISE {
        if lower.ends_with(phrase) {
            let cut = trimmed.len() - phrase.len();
            let boundary = cut == 0
                || trimmed[..cut]
                    .chars()
                    .next_back()
                    .map(|c| !c.is_alphanumeric())
                    .unwrap_or(true);
            if !boundary {
                continue;
            }
            let head = trimmed[..cut].trim_end_matches(|c: char| {
                c.is_whitespace() || matches!(c, '-' | '–' | '—' | ':' | '|' | '•' | '~' | ',' | '–')
            });
            if head.is_empty() {
                continue;
            }
            // never leave only punctuation / a bare number
            if !head.chars().any(|c| c.is_alphabetic()) {
                continue;
            }
            return Some(head.to_owned());
        }
    }
    None
}

fn trim_title_separators(s: &str) -> String {
    s.trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '–' | '—' | ':' | '|' | '•' | '~'))
        .to_string()
}

/// Remove upload noise from a title: surrounding quotes, leading track number, bracketed
/// "(Official Video)"/"(Lyrics)"/"(Prod. by X)"/"[4K]" groups, pure-noise pipe segments, trailing
/// "Official Video"/"Lyrics"/"HD"/"Audio" and "prod. by ..." tails. Version markers such as
/// "(Sped Up)", "(Slowed + Reverb)", "(Remix)", "(Live)", "(feat. X)" are preserved.
pub fn clean_title(text: &str) -> String {
    let orig = text.trim();
    if orig.is_empty() {
        return String::new();
    }
    let mut s = orig
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '«' | '»' | '“' | '”' | '‘' | '’' | '„'))
        .trim()
        .to_owned();
    s = strip_leading_track_no(&s);
    s = remove_noise_brackets(&s);
    if s.contains('|') {
        let kept: Vec<String> = s
            .split('|')
            .map(|p| p.trim())
            .filter(|p| !p.is_empty() && !is_noise_group(p))
            .map(remove_noise_brackets)
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty())
            .collect();
        if !kept.is_empty() {
            s = kept.join(" | ");
        }
    }
    for _ in 0..8 {
        match strip_trailing_noise(&s) {
            Some(next) => s = next,
            None => break,
        }
    }
    // trailing "prod. by X" / "produced by X" without brackets
    let lower = s.to_lowercase();
    if lower.len() == s.len() {
        for needle in [" prod. by ", " prod by ", " produced by ", " prod. "] {
            if let Some(pos) = lower.find(needle) {
                let head = lower[..pos].trim_end();
                if !head.is_empty() && s[..pos].trim().chars().any(|c| c.is_alphabetic()) {
                    s = s[..pos].trim_end().to_owned();
                    break;
                }
            }
        }
    }
    s = remove_noise_brackets(&s);
    s = trim_title_separators(&s);
    let collapsed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() || !collapsed.chars().any(|c| c.is_alphanumeric()) {
        return orig
            .trim_matches(|c: char| matches!(c, '"' | '\'' | '«' | '»' | '“' | '”' | '‘' | '’' | '„'))
            .trim()
            .to_owned();
    }
    collapsed
}

/// An artist occurrence found inside a title / file stem.
pub struct ArtistInTitle {
    /// Canonical artist (or canonical collaborator list, e.g. "T-Pain, Rick Ross").
    pub artist: String,
    /// Title with the artist occurrence and the separator removed, upload noise cleaned.
    pub title: String,
}

/// Resolve a title segment as an artist. Trailing bracketed groups are peeled off first:
/// noise groups ("(Official Video)") are dropped, version groups ("(Sped Up)") are returned so
/// they can be re-attached to the title after the artist name is removed.
fn resolve_artist_segment(seg: &str) -> Option<(String, String)> {
    let mut work = seg.trim();
    if work.is_empty() {
        return None;
    }
    let mut kept: Vec<String> = Vec::new();
    loop {
        let t = work.trim_end();
        let (open, close) = if t.ends_with(')') {
            ('(', ')')
        } else if t.ends_with(']') {
            ('[', ']')
        } else if t.ends_with('}') {
            ('{', '}')
        } else {
            break;
        };
        let Some(pos) = t.rfind(open) else { break };
        if pos == 0 {
            break;
        }
        let inner = &t[pos + 1..t.len() - 1];
        if !is_noise_group(inner) {
            kept.push(format!("{open}{inner}{close}"));
        }
        work = t[..pos].trim_end();
    }
    if work.is_empty() {
        return None;
    }
    let canonical = if let Some(c) = resolve_artist(work) {
        c.to_owned()
    } else {
        let (c, any) = resolve_artist_field_checked(work);
        if any {
            c
        } else {
            return None;
        }
    };
    kept.reverse();
    Some((canonical, kept.join(" ")))
}

fn append_brackets(title: &str, brackets: &str) -> String {
    if brackets.is_empty() {
        title.to_owned()
    } else if title.is_empty() {
        brackets.to_owned()
    } else {
        format!("{title} {brackets}")
    }
}

/// Find which part of a title is the artist and which is the song title, in every common shape:
/// `Artist - Title`, `Title - Artist`, `Artist | Title`, `Title | Artist`, `Artist: Title`,
/// `Artist – Title`, `Artist — Title`, and a known nick glued in front (`T-Pain Buy U a Drank`,
/// `pastel ghost iris`). Upload noise is stripped first, and the title part is cleaned too.
/// `Artist` names on either side are compared with the alias database, so `iris - pastel_ghost`
/// comes out as Pastel Ghost + `iris`, and `dark beach - pastel ghost (sped up)` as
/// Pastel Ghost + `dark beach (sped up)`.
pub fn detect_artist_in_title(text: &str) -> Option<ArtistInTitle> {
    let raw = text.trim();
    if raw.is_empty() {
        return None;
    }
    let cleaned = clean_title(raw);
    let work_owned = if cleaned.is_empty() { raw.to_owned() } else { cleaned };
    let s = work_owned.as_str();

    const SEPS: &[&str] = &[
        " - ", " – ", " — ", " ‒ ", " ― ", "–", "—", " | ", "|", " : ", " ~ ", " // ",
    ];
    let mut cuts: Vec<(usize, usize)> = Vec::new();
    for sep in SEPS {
        let mut from = 0usize;
        while from <= s.len() {
            let Some(rel) = s[from..].find(sep) else { break };
            let pos = from + rel;
            cuts.push((pos, sep.len()));
            from = pos + sep.len();
        }
    }
    cuts.sort_by_key(|&(p, l)| (p, std::cmp::Reverse(l)));
    cuts.dedup_by_key(|c| c.0);

    // artist on the left: "Artist - Title"
    for &(pos, len) in &cuts {
        let left = s[..pos].trim();
        let right = s[pos + len..].trim();
        if left.is_empty() || right.is_empty() {
            continue;
        }
        if let Some((artist, brackets)) = resolve_artist_segment(left) {
            let clean_right = clean_title(right);
            if clean_right.is_empty() {
                continue;
            }
            let title = clean_title(&append_brackets(&clean_right, &brackets));
            if !title.is_empty() {
                return Some(ArtistInTitle { artist, title });
            }
        }
    }
    // artist on the right: "Title - Artist" (also "Song - Part 2 - Artist")
    for &(pos, len) in cuts.iter().rev() {
        let left = s[..pos].trim();
        let right = s[pos + len..].trim();
        if left.is_empty() || right.is_empty() {
            continue;
        }
        if let Some((artist, brackets)) = resolve_artist_segment(right) {
            let clean_left = clean_title(left);
            if clean_left.is_empty() {
                continue;
            }
            let title = clean_title(&append_brackets(&clean_left, &brackets));
            if !title.is_empty() {
                return Some(ArtistInTitle { artist, title });
            }
        }
    }
    // glued prefix without a separator: "T-Pain Buy U a Drank", "pastel ghost iris"
    if let Some(m) = detect_in_title(s) {
        let rest = clean_title(&m.rest);
        if !rest.is_empty() && !same_key(&rest, m.artist) {
            return Some(ArtistInTitle {
                artist: m.artist.to_owned(),
                title: rest,
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn db_size_is_300_plus() {
        let n = artist_count();
        let a = alias_total();
        assert!(n >= 1500, "artist db too small: {n}");
        assert!(a >= 4000, "alias total too small: {a}");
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
        assert!(detect_in_title("Death of a Bachelor").is_none());
        assert!(detect_in_title("Nothing Else Matters").is_none());
        assert!(detect_in_title("Down Bad").is_none());
        assert!(detect_in_title("Shame on You").is_none());
        assert!(detect_in_title("Crimes of Passion").is_none());
        assert!(detect_in_title("The Band Played On").is_none());
        assert!(detect_in_title("The Cure for Loneliness").is_none());
        assert!(detect_in_title("Brandy (You're a Fine Girl)").is_none());
        // ...while distinctive single-word and multi-word names still resolve glued in front
        let m = detect_in_title("Radiohead Creep").unwrap();
        assert_eq!(m.artist, "Radiohead");
        assert_eq!(m.rest, "Creep");
        let m = detect_in_title("Rauw Alejandro Todo de Ti").unwrap();
        assert_eq!(m.artist, "Rauw Alejandro");
        assert_eq!(m.rest, "Todo de Ti");
        // a title that consists only of the artist name is not split into two fields
        assert!(detect_in_title("Pastel Ghost").is_none());
    }

    #[test]
    fn resolves_expanded_database_artists() {
        let cases: &[(&str, &str)] = &[
            ("Rauw Alejandro", "Rauw Alejandro"),
            ("rauw alejandro band", "Rauw Alejandro"),
            ("peso pluma", "Peso Pluma"),
            ("grupo frontera", "Grupo Frontera"),
            ("Junior H", "Junior H"),
            ("Carin León", "Carín León"),
            ("carin leon", "Carín León"),
            ("Aya Nakamura", "Aya Nakamura"),
            ("aya_nakamura", "Aya Nakamura"),
            ("Stromae", "Stromae"),
            ("Aya Nakamura", "Aya Nakamura"),
            ("Burna Boy", "Burna Boy"),
            ("TitoM", "TitoM"),
            ("Uncle Waffles", "Uncle Waffles"),
            ("Diljit Dosanjh", "Diljit Dosanjh"),
            ("diljit dosanjh band", "Diljit Dosanjh"),
            ("Karan Aujla", "Karan Aujla"),
            ("fromis_9", "fromis_9"),
            ("IZ*ONE", "IZ*ONE"),
            ("izone", "IZ*ONE"),
            ("NewJeans", "NewJeans"),
            ("new jeans", "NewJeans"),
            ("Mrs. GREEN APPLE", "Mrs. GREEN APPLE"),
            ("mrs green apple", "Mrs. GREEN APPLE"),
            ("Yellow Magic Orchestra", "Yellow Magic Orchestra"),
            ("ymo", "Yellow Magic Orchestra"),
            ("Miki Matsubara", "Miki Matsubara"),
            ("Mariya Takeuchi", "Mariya Takeuchi"),
            ("Max Barskih", "Max Barskih"),
            ("Макс Барских", "Max Barskih"),
            ("Go_A", "Go_A"),
            ("go a band", "Go_A"),
            ("Jerry Heil", "Jerry Heil"),
            ("Okean Elzy", "Океан Ельзи"),
            ("okean elzy band", "Океан Ельзи"),
            ("TumaniYO", "TumaniYO"),
            ("Big Baby Tape", "Big Baby Tape"),
            ("Kalush Orchestra", "Kalush Orchestra"),
            ("Loreen", "Loreen"),
            ("Röyksopp", "Röyksopp"),
            ("royksopp", "Röyksopp"),
            ("Kraftwerk", "Kraftwerk"),
            ("Måneskin", "Måneskin"),
            ("maneskin", "Måneskin"),
            ("Bad Gyal", "Bad Gyal"),
            ("The Beaches", "The Beaches"),
            ("Six60", "Six60"),
            ("fat freddys drop", "Fat Freddy's Drop"),
        ];
        for (input, want) in cases {
            assert_eq!(resolve_artist(input), Some(*want), "input {input:?}");
        }
        // distinct new artists survive the merge without collapsing into each other
        assert_eq!(resolve_artist("The Knife"), Some("The Knife"));
        assert_eq!(resolve_artist("Fever Ray"), Some("Fever Ray"));
        assert_eq!(resolve_artist("Death"), Some("Death"));
        assert_eq!(resolve_artist("Sleep"), Some("Sleep"));
        assert_eq!(resolve_artist("Nothing"), Some("Nothing"));
    }

    #[test]
    fn cleans_upload_noise_from_titles() {
        assert_eq!(clean_title("Pastel Ghost - iris (Official Video)"), "Pastel Ghost - iris");
        assert_eq!(clean_title("Song (Official Audio) [HD]"), "Song");
        assert_eq!(clean_title("Song (Lyrics)"), "Song");
        assert_eq!(clean_title("Song [prod. by Metro]"), "Song");
        assert_eq!(clean_title("Song (Prod. by X)"), "Song");
        assert_eq!(clean_title("Song Official Video"), "Song");
        assert_eq!(clean_title("Song | Lyrics"), "Song");
        assert_eq!(clean_title("01. Song Title"), "Song Title");
        assert_eq!(clean_title("\"Quoted Song\""), "Quoted Song");
        // version markers and featured artists stay in the title
        assert_eq!(clean_title("dark beach (sped up)"), "dark beach (sped up)");
        assert_eq!(clean_title("Song (Slowed + Reverb)"), "Song (Slowed + Reverb)");
        assert_eq!(clean_title("Song (feat. Mareux)"), "Song (feat. Mareux)");
        assert_eq!(clean_title("Song (Remastered 2011)"), "Song (Remastered 2011)");
        assert_eq!(clean_title("Song [Remix]"), "Song [Remix]");
    }

    #[test]
    fn detects_artist_on_either_side_of_title() {
        let m = detect_artist_in_title("dark beach - pastel ghost (sped up)").unwrap();
        assert_eq!(m.artist, "Pastel Ghost");
        assert_eq!(m.title, "dark beach (sped up)");
        let m = detect_artist_in_title("TV GIRL - not allowed (Official Video)").unwrap();
        assert_eq!(m.artist, "TV Girl");
        assert_eq!(m.title, "not allowed");
        let m = detect_artist_in_title("iris - pastel_ghost").unwrap();
        assert_eq!(m.artist, "Pastel Ghost");
        assert_eq!(m.title, "iris");
        let m = detect_artist_in_title("Pastel Ghost — iris").unwrap();
        assert_eq!(m.artist, "Pastel Ghost");
        assert_eq!(m.title, "iris");
        let m = detect_artist_in_title("T-Pain Buy U a Drank (Lyrics)").unwrap();
        assert_eq!(m.artist, "T-Pain");
        assert_eq!(m.title, "Buy U a Drank");
        let m = detect_artist_in_title("Pastel Ghost - iris (Official Audio)").unwrap();
        assert_eq!(m.artist, "Pastel Ghost");
        assert_eq!(m.title, "iris");
        // song title alone or an ordinary sentence is not split
        assert!(detect_artist_in_title("not allowed").is_none());
        assert!(detect_artist_in_title("Home Sweet Home").is_none());
    }
}
