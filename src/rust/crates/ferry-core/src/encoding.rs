//! The encodings of text in the files.

use encoding_rs::Encoding;

use crate::code_pages::{CODE_PAGES, CodePage};
use crate::diagnostics::TextFlaws;

/// An encoding that text can be decoded from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextEncoding(Kind);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// One of the web's.
    Web(&'static Encoding),
    /// One the web doesn't have, or takes for another.
    CodePage(&'static CodePage),
}

impl TextEncoding {
    pub const UTF_8: Self = Self::web(encoding_rs::UTF_8);
    pub const WINDOWS_1252: Self = Self::web(encoding_rs::WINDOWS_1252);

    pub(crate) const fn web(encoding: &'static Encoding) -> Self {
        Self(Kind::Web(encoding))
    }

    /// That of the code page for which `is_it`.
    fn code_page(is_it: impl Fn(&CodePage) -> bool) -> Option<Self> {
        let page = CODE_PAGES.iter().find(|page| is_it(page))?;
        Some(Self(Kind::CodePage(page)))
    }

    /// The encoding of this name: one of the web's
    /// (<https://encoding.spec.whatwg.org/#names-and-labels>), but those of ISO
    /// mean what they say; or a code page, like `cp850`, `IBM850` or
    /// `windows-936`, or one of a Mac, by the names iconv has for them.
    pub fn for_label(label: &str) -> Option<Self> {
        let label = label.trim().to_ascii_uppercase();
        let label = match label.as_str() {
            // To the web, these are names of encodings of Windows.
            "ISO8859-1" | "ISO88591" | "ISO_8859-1" | "ISO_8859-1:1987" | "ISO-IR-100"
            | "LATIN1" | "L1" | "CSISOLATIN1" | "CP819" | "IBM819" => "ISO-8859-1",
            "ISO8859-9" | "ISO88599" | "ISO_8859-9" | "ISO_8859-9:1989" | "ISO-IR-148"
            | "LATIN5" | "L5" | "CSISOLATIN5" => "ISO-8859-9",
            "ISO8859-11" | "ISO885911" | "ISO_8859-11" => "ISO-8859-11",
            // The web doesn't have these names.
            "LATIN9" => "ISO-8859-15",
            "MACROMAN" => "MACINTOSH",
            // The web's x-mac-cyrillic is the Ukrainian variant.
            "MACCYRILLIC" | "MACUKRAINE" => "X-MAC-CYRILLIC",
            // No encoding of text, but a way to get at bytes in a browser.
            "X-USER-DEFINED" => return None,
            label => label,
        };
        Self::code_page(|page| page.name == label)
            .or_else(|| Encoding::for_label_no_replacement(label.as_bytes()).map(Self::web))
            .or_else(|| {
                let number = ["CP", "IBM", "WINDOWS", "MS"]
                    .iter()
                    .find_map(|prefix| label.strip_prefix(prefix))?;
                Self::for_code_page(number.trim_start_matches('-').parse().ok()?)
            })
    }

    /// The encoding of the code page that has this number on Windows.
    pub(crate) fn for_code_page(number: i32) -> Option<Self> {
        if let Some(encoding) = Self::code_page(|page| page.number == number) {
            return Some(encoding);
        }
        let encoding = match number {
            708 => encoding_rs::ISO_8859_6,
            866 => encoding_rs::IBM866,
            932 => encoding_rs::SHIFT_JIS,
            936 | 51936 => encoding_rs::GBK,
            949 | 51949 => encoding_rs::EUC_KR,
            950 => encoding_rs::BIG5,
            1200 => encoding_rs::UTF_16LE,
            1201 => encoding_rs::UTF_16BE,
            10000 => encoding_rs::MACINTOSH,
            10007 | 10017 => encoding_rs::X_MAC_CYRILLIC,
            20127 => encoding_rs::WINDOWS_1252,
            20866 => encoding_rs::KOI8_R,
            20932 | 51932 => encoding_rs::EUC_JP,
            21866 => encoding_rs::KOI8_U,
            50220..=50222 => encoding_rs::ISO_2022_JP,
            54936 => encoding_rs::GB18030,
            65001 => encoding_rs::UTF_8,
            874 | 1250..=1258 => return Self::for_label(&format!("windows-{number}")),
            28591..=28606 => return Self::for_label(&format!("iso-8859-{}", number - 28590)),
            _ => return None,
        };
        Some(Self::web(encoding))
    }

    pub fn name(self) -> &'static str {
        match self.0 {
            Kind::Web(encoding) => encoding.name(),
            Kind::CodePage(page) => page.name,
        }
    }

    /// Whether the bytes of ASCII are ASCII, whatever is before them (in code
    /// page 864 all but the percent sign).
    pub fn is_ascii_compatible(self) -> bool {
        match self.0 {
            Kind::Web(encoding) => encoding.is_ascii_compatible(),
            Kind::CodePage(_) => true,
        }
    }

    /// Whether `bytes` are the same text in ASCII.
    pub(crate) fn is_ascii(self, bytes: &[u8]) -> bool {
        let percent_differs = matches!(self.0, Kind::CodePage(page) if page.percent_sign() != '%');
        self.is_ascii_compatible()
            && bytes.is_ascii()
            && !(percent_differs && bytes.contains(&b'%'))
    }

    /// Decode text from a field of a file, appending it to `out`, the way
    /// ReadStat (and so haven) converts text with iconv: a character cut off
    /// at the end (what a writer leaves when it cuts a multi-byte character at
    /// the field's width) is dropped, and each other malformed sequence
    /// becomes U+FFFD. A BOM is text like any other: a field isn't a document.
    /// Returns whether there was either.
    pub(crate) fn decode_into(self, bytes: &[u8], out: &mut String) -> TextFlaws {
        match self.0 {
            Kind::Web(encoding) => decode_web(bytes, encoding, out),
            Kind::CodePage(page) => {
                let mut invalid = false;
                out.extend(bytes.iter().map(|&byte| {
                    let char = page.char(byte);
                    invalid |= char == char::REPLACEMENT_CHARACTER;
                    char
                }));
                TextFlaws {
                    invalid,
                    ..TextFlaws::default()
                }
            }
        }
    }
}

/// [`TextEncoding::decode_into`] for one of the web's encodings.
fn decode_web(bytes: &[u8], encoding: &'static Encoding, out: &mut String) -> TextFlaws {
    if encoding == encoding_rs::UTF_8
        && let Ok(s) = std::str::from_utf8(bytes)
    {
        out.push_str(s);
        return TextFlaws::default();
    }
    let mut decoder = encoding.new_decoder_without_bom_handling();
    // `decode_to_string` never grows `out`: reserve the worst case so the
    // whole field is decoded in one call.
    let max_len = decoder
        .max_utf8_buffer_length(bytes.len())
        .unwrap_or_else(|| bytes.len().saturating_mul(4));
    out.reserve(max_len);
    // `last = false`: a sequence the input ends inside stays pending in the
    // decoder instead of becoming U+FFFD, and is dropped, as iconv's EINVAL
    // ("incomplete multibyte sequence"), which ReadStat accepts.
    let (_, _, invalid) = decoder.decode_to_string(bytes, out, false);
    // It becomes U+FFFD if the decoder is told that this was all.
    let len = out.len();
    let cut_off = !encoding.is_single_byte() && {
        out.reserve(char::REPLACEMENT_CHARACTER.len_utf8());
        decoder.decode_to_string(&[], out, true).2
    };
    out.truncate(len);
    TextFlaws {
        invalid,
        cut_off,
        ..TextFlaws::default()
    }
}

#[cfg(test)]
mod tests {
    use super::TextEncoding;
    use encoding_rs::{
        BIG5, EUC_JP, EUC_KR, Encoding, GB18030, GBK, SHIFT_JIS, UTF_8, WINDOWS_1252,
    };

    fn decode(bytes: &[u8], encoding: &'static Encoding) -> String {
        let mut text = String::new();
        TextEncoding::web(encoding).decode_into(bytes, &mut text);
        text
    }

    #[test]
    fn a_code_page_is_known_by_its_number() {
        let name = |number| TextEncoding::for_code_page(number).map(TextEncoding::name);
        for (number, expected) in [
            (437, "CP437"),
            (874, "windows-874"),
            (936, "GBK"),
            (1250, "windows-1250"),
            (1258, "windows-1258"),
            (28591, "ISO-8859-1"),
            (28592, "ISO-8859-2"),
            (28599, "ISO-8859-9"),
            (28605, "ISO-8859-15"),
            (65001, "UTF-8"),
        ] {
            assert_eq!(name(number), Some(expected), "{number}");
        }
        // There is no ISO-8859-12.
        for number in [-1, 0, 1249, 1259, 28590, 28602, 28607] {
            assert_eq!(name(number), None, "{number}");
        }
    }

    /// `text` encoded in `encoding`.
    fn encoded(text: &str, encoding: &'static Encoding) -> Vec<u8> {
        let (bytes, _, unmappable) = encoding.encode(text);
        assert!(!unmappable, "{text:?} in {}", encoding.name());
        bytes.into_owned()
    }

    const MULTI_BYTE: [&Encoding; 7] = [UTF_8, GBK, GB18030, BIG5, SHIFT_JIS, EUC_JP, EUC_KR];

    /// A multi-byte character in each encoding: CJK text all of them have.
    const CHAR: &str = "\u{4e2d}"; // 中

    #[test]
    fn whole_text_is_decoded() {
        for encoding in MULTI_BYTE {
            let text = format!("ab{CHAR}cd{CHAR}");
            assert_eq!(
                decode(&encoded(&text, encoding), encoding),
                text,
                "{}",
                encoding.name()
            );
        }
        assert_eq!(decode(b"D\xfcsseldorf", WINDOWS_1252), "D\u{fc}sseldorf");
        assert_eq!(decode(b"", UTF_8), "");
    }

    #[test]
    fn a_character_cut_off_at_the_end_is_dropped() {
        for encoding in MULTI_BYTE {
            let bytes = encoded(&format!("ab{CHAR}"), encoding);
            for cut in 1..encoded(CHAR, encoding).len() {
                let field = &bytes[..bytes.len() - cut];
                assert_eq!(
                    decode(field, encoding),
                    "ab",
                    "{} cut {cut}",
                    encoding.name()
                );
            }
        }
        // The last byte of a 4-byte UTF-8 character cut off.
        assert_eq!(decode(b"ab\xf0\x9f\x98", UTF_8), "ab");
        // A GB18030 4-byte character cut off after 2 bytes.
        let four = encoded("\u{20000}", GB18030);
        assert_eq!(four.len(), 4);
        assert_eq!(decode(&[b"ab", &four[..2]].concat(), GB18030), "ab");
    }

    #[test]
    fn malformed_bytes_before_the_end_become_replacement_characters() {
        assert_eq!(decode(b"ab\xffdef", UTF_8), "ab\u{fffd}def");
        assert_eq!(decode(b"\xe4\xb8xyz", UTF_8), "\u{fffd}xyz");
        // A lead byte followed by a byte that can't continue it.
        let lead = encoded(CHAR, GBK)[0];
        assert_eq!(decode(&[b'a', lead, 0x20, b'b'], GBK), "a\u{fffd} b");
    }

    #[test]
    fn a_malformed_byte_at_the_end_that_starts_no_character_becomes_a_replacement_character() {
        assert_eq!(decode(b"ab\xff", UTF_8), "ab\u{fffd}");
        assert_eq!(decode(b"ab\x80", UTF_8), "ab\u{fffd}");
    }

    #[test]
    fn a_bom_is_kept_as_text() {
        assert_eq!(decode(b"\xef\xbb\xbfab", UTF_8), "\u{feff}ab");
    }

    /// Whether `bytes` had malformed sequences, and whether they end inside a
    /// character, decoded as `encoding`.
    fn flaws(bytes: &[u8], encoding: &'static Encoding) -> (bool, bool) {
        let flaws = TextEncoding::web(encoding).decode_into(bytes, &mut String::new());
        (flaws.invalid, flaws.cut_off)
    }

    #[test]
    fn malformed_bytes_are_reported() {
        assert_eq!(flaws(b"ab\xffdef", UTF_8), (true, false));
        assert_eq!(flaws(b"ab\xff", UTF_8), (true, false));
        assert_eq!(flaws(&[b'a', 0x81, 0x20, b'b'], GBK), (true, false));
        assert_eq!(flaws(b"\xff\xe4\xb8", UTF_8), (true, true));
    }

    #[test]
    fn a_cut_off_last_character_is_reported() {
        for encoding in MULTI_BYTE {
            let text = encoded(&format!("ab{CHAR}"), encoding);
            let name = encoding.name();
            assert_eq!(flaws(&text, encoding), (false, false), "{name}");
            let cut_off = &text[..text.len() - 1];
            assert_eq!(flaws(cut_off, encoding), (false, true), "{name}");
        }
        assert_eq!(flaws(b"D\xfcsseldorf", WINDOWS_1252), (false, false));
    }
}
