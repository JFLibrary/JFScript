// texts -- jfscript-ide's own texts in the UI language (G9 of docs/RICHTUNG.md): German, English,
// Spanish, Italian and French (S6, the languages of JFDiagrammer)
//
//   t!("Ausführen")              the text in the current language (&'static str); the German text
//                                is the key
//   tf!("Takt {}: {} Brennstoff", n, f)   the text with its {} filled in order (String)
//   sync() -> bool               follow the UI language (ui::i18n::language_code()): the column of
//                                this table and JFScript's messages (script::set_language); true
//                                when it changed.  Ide::frame_begin calls it every frame.  JFLib's
//                                language_code() is the code of the app catalogue's column: an
//                                app whose catalogue lacks a language (or that does not offer
//                                the library's languages) shows its English column there, and
//                                so do these texts
//   set_language(code) -> code   the column for a code ("de", "en", "es", "it", "fr", "fr-CH";
//                                another language: English, "" German), without the UI (tests);
//                                language()
//   TABLE                        locales/ide.tsv
//
// The table has the form of JFScript's script/locales/messages.tsv and JFLib's locales/ui.tsv:
// tab-separated UTF-8, the first row the language codes ("de\ten\tes\tit\tfr", the columns of
// messages.tsv), then a row per text with the German text first; lines that are empty or start
// with # are skipped; a missing or empty cell shows the English text, then the German one.  The
// demo app's --check (idedemo/src/checks.rs) reads the sources of this crate: every key of t! and
// tf! needs a row with a cell in every language and the same placeholders, every row a key.
//
// The texts of the host (its descriptions, its messages) are the host's; names, keywords and the
// script's own output are never translated.

use alloc::string::String;
use core::fmt::{Display, Write};
use core::sync::atomic::{AtomicUsize, Ordering};

use rt::sync::SpinLock;

/// the table (see the module comment)
pub const TABLE: &str = include_str!("locales/ide.tsv");

/// the text in the current language
macro_rules! t {
    ($de:literal) => {
        $crate::texts::tr($de)
    };
}

/// the text in the current language with its {} filled in order
macro_rules! tf {
    ($de:literal $(, $arg:expr)+ $(,)?) => {{
        if false {
            let _ = ::core::format_args!($de $(, $arg)+);
        }
        $crate::texts::fill($de, &[$(&$arg as &dyn ::core::fmt::Display),+])
    }};
}

// the column of the current language: 0 is German (the keys), usize::MAX not chosen yet
static COL: AtomicUsize = AtomicUsize::new(0);
// the UI language code sync() saw last
static SEEN: SpinLock<Option<String>> = SpinLock::new(None);

/// follow the UI language: this table's column and script::set_language; true when it changed
pub fn sync() -> bool {
    let code = ui::i18n::language_code();
    {
        let mut s = SEEN.lock();
        if s.as_deref() == Some(code.as_str()) {
            return false;
        }
        *s = Some(code.clone());
    }
    set_language(&code);
    script::set_language(&code);
    true
}

/// the column for a code (see the module comment) -> the code taken
pub fn set_language(code: &str) -> &'static str {
    let k = column(code);
    COL.store(k, Ordering::Relaxed);
    languages().nth(k).unwrap_or("de")
}

/// the code of the current column ("de" at the start)
pub fn language() -> &'static str {
    languages().nth(COL.load(Ordering::Relaxed)).unwrap_or("de")
}

/// the codes of the table's columns
pub fn languages() -> impl Iterator<Item = &'static str> {
    TABLE.split('\n').next().unwrap_or("de").split('\t').map(|c| c.trim())
}

fn column(code: &str) -> usize {
    let code = code.trim();
    if code.is_empty() {
        return 0;
    }
    let primary = |t: &str| String::from(t.split(['-', '_']).next().unwrap_or(t));
    let want = primary(code);
    languages().position(|c| c.eq_ignore_ascii_case(code) || primary(c).eq_ignore_ascii_case(&want)).unwrap_or_else(english)
}

fn english() -> usize {
    languages().position(|c| c == "en").unwrap_or(0)
}

/// the rows of the table: (key, the line) without the header, comments and empty lines
pub fn rows() -> impl Iterator<Item = (&'static str, &'static str)> {
    TABLE.split('\n').skip(1).map(|l| l.strip_suffix('\r').unwrap_or(l)).filter(|l| !l.is_empty() && !l.starts_with('#')).map(|l| (l.split('\t').next().unwrap_or(""), l))
}

/// a key in the current language
pub fn tr(de: &'static str) -> &'static str {
    let k = COL.load(Ordering::Relaxed);
    if k == 0 {
        return de;
    }
    let Some((_, row)) = rows().find(|(key, _)| *key == de) else { return de };
    let cell = |i: usize| row.split('\t').nth(i).filter(|c| !c.is_empty());
    cell(k).or_else(|| cell(english())).unwrap_or(de)
}

/// (tf!) the text in the current language with its {} filled in order; {{ and }} are braces
pub fn fill(de: &'static str, args: &[&dyn Display]) -> String {
    let text = tr(de);
    let mut out = String::with_capacity(text.len() + 16 * args.len());
    let mut next = 0;
    let mut rest = text;
    while let Some(p) = rest.find(['{', '}']) {
        out.push_str(&rest[..p]);
        let r = &rest[p..];
        if r.starts_with("{{") || r.starts_with("}}") {
            out.push_str(&r[..1]);
            rest = &r[2..];
        } else if r.starts_with("{}") {
            match args.get(next) {
                Some(a) => {
                    let _ = write!(out, "{}", a);
                }
                None => out.push_str("{}"),
            }
            next += 1;
            rest = &r[2..];
        } else {
            out.push_str(&r[..1]);
            rest = &r[1..];
        }
    }
    out.push_str(rest);
    out
}
