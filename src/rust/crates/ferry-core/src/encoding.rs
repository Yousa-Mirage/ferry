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
    /// ISO-8859-1 with its control characters: the web takes it for
    /// Windows-1252.
    Latin1,
    /// Another ISO encoding that the web takes for one of Windows, which has
    /// characters for the control characters 0x80 to 0x9F, and is the same otherwise.
    Iso {
        windows: &'static Encoding,
        name: &'static str,
    },
    CodePage(&'static CodePage),
}

impl TextEncoding {
    pub const UTF_8: Self = Self::web(encoding_rs::UTF_8);
    pub const WINDOWS_1252: Self = Self::web(encoding_rs::WINDOWS_1252);
    pub(crate) const LATIN1: Self = Self(Kind::Latin1);
    pub(crate) const ISO_8859_9: Self = Self::iso(encoding_rs::WINDOWS_1254, "ISO-8859-9");
    pub(crate) const ISO_8859_11: Self = Self::iso(encoding_rs::WINDOWS_874, "ISO-8859-11");

    pub(crate) const fn web(encoding: &'static Encoding) -> Self {
        Self(Kind::Web(encoding))
    }

    const fn iso(windows: &'static Encoding, name: &'static str) -> Self {
        Self(Kind::Iso { windows, name })
    }

    /// The encoding of this name: one of the web's
    /// (<https://encoding.spec.whatwg.org/#names-and-labels>), but those of ISO
    /// mean what they say; or a code page, like `cp850`, `IBM850` or
    /// `windows-936`, or one of a Mac, by the names iconv has for them.
    pub fn for_label(label: &str) -> Option<Self> {
        let label = label.trim().to_ascii_uppercase();
        // To the web, most of these are names of encodings of Windows.
        match label.as_str() {
            "ISO-8859-1" | "ISO8859-1" | "ISO88591" | "ISO_8859-1" | "ISO_8859-1:1987"
            | "ISO-IR-100" | "LATIN1" | "L1" | "CSISOLATIN1" | "CP819" | "IBM819" => {
                return Some(Self::LATIN1);
            }
            "ISO-8859-9" | "ISO8859-9" | "ISO88599" | "ISO_8859-9" | "ISO_8859-9:1989"
            | "ISO-IR-148" | "LATIN5" | "L5" | "CSISOLATIN5" => return Some(Self::ISO_8859_9),
            "ISO-8859-11" | "ISO8859-11" | "ISO885911" | "ISO_8859-11" => {
                return Some(Self::ISO_8859_11);
            }
            "LATIN9" => return Some(Self::web(encoding_rs::ISO_8859_15)),
            // No encoding of text, but a way to get at bytes in a browser.
            "X-USER-DEFINED" => return None,
            _ => {}
        }
        if let Some(encoding) = Encoding::for_label_no_replacement(label.as_bytes()) {
            return Some(Self::web(encoding));
        }
        match label.as_str() {
            "MACROMAN" => return Some(Self::web(encoding_rs::MACINTOSH)),
            // The web's x-mac-cyrillic is the Ukrainian variant.
            "MACCYRILLIC" | "MACUKRAINE" => return Some(Self::web(encoding_rs::X_MAC_CYRILLIC)),
            _ => {}
        }
        if let Some(page) = CODE_PAGES.iter().find(|page| page.name == label) {
            return Some(Self(Kind::CodePage(page)));
        }
        let number = ["CP", "IBM", "WINDOWS", "MS"]
            .iter()
            .find_map(|prefix| label.strip_prefix(prefix))?;
        Self::for_code_page(number.trim_start_matches('-').parse().ok()?)
    }

    /// The encoding of the code page that has this number on Windows.
    pub(crate) fn for_code_page(number: i32) -> Option<Self> {
        if let Some(page) = CODE_PAGES.iter().find(|page| page.number == number) {
            return Some(Self(Kind::CodePage(page)));
        }
        let encoding = match number {
            28591 => return Some(Self::LATIN1),
            28599 => return Some(Self::ISO_8859_9),
            708 | 28596 => encoding_rs::ISO_8859_6,
            866 => encoding_rs::IBM866,
            874 => encoding_rs::WINDOWS_874,
            932 => encoding_rs::SHIFT_JIS,
            936 | 51936 => encoding_rs::GBK,
            949 | 51949 => encoding_rs::EUC_KR,
            950 => encoding_rs::BIG5,
            1200 => encoding_rs::UTF_16LE,
            1201 => encoding_rs::UTF_16BE,
            1250 => encoding_rs::WINDOWS_1250,
            1251 => encoding_rs::WINDOWS_1251,
            1252 | 20127 => encoding_rs::WINDOWS_1252,
            1253 => encoding_rs::WINDOWS_1253,
            1254 => encoding_rs::WINDOWS_1254,
            1255 => encoding_rs::WINDOWS_1255,
            1256 => encoding_rs::WINDOWS_1256,
            1257 => encoding_rs::WINDOWS_1257,
            1258 => encoding_rs::WINDOWS_1258,
            10000 => encoding_rs::MACINTOSH,
            10007 | 10017 => encoding_rs::X_MAC_CYRILLIC,
            20866 => encoding_rs::KOI8_R,
            20932 | 51932 => encoding_rs::EUC_JP,
            21866 => encoding_rs::KOI8_U,
            28592 => encoding_rs::ISO_8859_2,
            28593 => encoding_rs::ISO_8859_3,
            28594 => encoding_rs::ISO_8859_4,
            28595 => encoding_rs::ISO_8859_5,
            28597 => encoding_rs::ISO_8859_7,
            28598 => encoding_rs::ISO_8859_8,
            28603 => encoding_rs::ISO_8859_13,
            28605 => encoding_rs::ISO_8859_15,
            50220..=50222 => encoding_rs::ISO_2022_JP,
            54936 => encoding_rs::GB18030,
            65001 => encoding_rs::UTF_8,
            _ => return None,
        };
        Some(Self::web(encoding))
    }

    pub fn name(self) -> &'static str {
        match self.0 {
            Kind::Web(encoding) => encoding.name(),
            Kind::Latin1 => "ISO-8859-1",
            Kind::Iso { name, .. } => name,
            Kind::CodePage(page) => page.name,
        }
    }

    /// Whether the bytes of ASCII are ASCII, whatever is before them (in code
    /// page 864 all but the percent sign).
    pub fn is_ascii_compatible(self) -> bool {
        match self.0 {
            Kind::Web(encoding) => encoding.is_ascii_compatible(),
            Kind::Latin1 | Kind::Iso { .. } | Kind::CodePage(_) => true,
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
            Kind::Latin1 => {
                // Each byte is the code point U+0000..U+00FF.
                out.extend(bytes.iter().map(|&byte| char::from(byte)));
                TextFlaws::default()
            }
            Kind::Iso { windows, .. } => {
                let is_control = |byte: &u8| (0x80..0xA0).contains(byte);
                let mut flaws = TextFlaws::default();
                for part in bytes.chunk_by(|a, b| is_control(a) == is_control(b)) {
                    if is_control(&part[0]) {
                        out.extend(part.iter().map(|&byte| char::from(byte)));
                    } else {
                        flaws.add(decode_web(part, windows, out));
                    }
                }
                flaws
            }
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
