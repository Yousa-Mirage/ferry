//! The encodings that SPSS files say their text is in.

use crate::WarningKind;
use crate::encoding::TextEncoding;

/// The encoding of a code page, which older files have in record 7/3: the
/// numbers of Windows, but for the first ones.
fn encoding_of_code_page(code_page: i32) -> Option<TextEncoding> {
    match code_page {
        // 7-bit and 8-bit ASCII.
        2 | 3 => Some(TextEncoding::WINDOWS_1252),
        // "DEC Kanji", taken for Windows' like ReadStat does.
        4 => TextEncoding::for_code_page(932),
        28591 => Some(TextEncoding::LATIN1),
        28599 => Some(TextEncoding::ISO_8859_9),
        _ => TextEncoding::for_code_page(code_page),
    }
}

/// The encoding of this name, which newer files have in record 7/20. SPSS and
/// the web disagree on what some of ISO's are.
fn encoding_of_name(name: &str) -> Option<TextEncoding> {
    match name.trim().to_ascii_uppercase().as_str() {
        "ISO-8859-1" | "ISO8859-1" | "ISO_8859-1" | "LATIN1" => Some(TextEncoding::LATIN1),
        "ISO-8859-9" | "ISO8859-9" | "ISO_8859-9" | "LATIN5" => Some(TextEncoding::ISO_8859_9),
        "ISO-8859-11" | "ISO8859-11" | "ISO_8859-11" => Some(TextEncoding::ISO_8859_11),
        _ => TextEncoding::for_label(name),
    }
}

/// The encoding of the text of a file that has encodings of these `names`
/// (record 7/20) and these `code_pages` (record 7/3): that of the first name,
/// or else the last code page, that can be decoded, or else Windows-1252. With
/// a warning if this isn't what the file says.
pub fn find_encoding(names: &[&[u8]], code_pages: &[i32]) -> (TextEncoding, Option<WarningKind>) {
    let names: Vec<_> = names.iter().map(|n| String::from_utf8_lossy(n)).collect();
    if let Some(encoding) = names.iter().find_map(|name| encoding_of_name(name)) {
        return (encoding, None);
    }
    let of_code_page = code_pages
        .iter()
        .rev()
        .find_map(|&page| encoding_of_code_page(page));
    let encoding = of_code_page.unwrap_or(TextEncoding::WINDOWS_1252);
    let unsupported = |code, name| {
        Some(WarningKind::UnsupportedEncoding {
            code,
            name,
            decoded_as: encoding.name(),
        })
    };
    let warning = match (names.first(), code_pages.last()) {
        // That of a damaged file can be long.
        (Some(name), _) => unsupported(None, Some(name.trim().chars().take(40).collect())),
        (None, Some(&code)) if of_code_page.is_none() => unsupported(Some(code), None),
        _ => None,
    };
    (encoding, warning)
}

#[cfg(test)]
mod tests {
    use super::{TextEncoding, WarningKind, find_encoding};

    #[test]
    fn the_name_of_an_encoding_goes_before_the_code_page() {
        let (encoding, warning) = find_encoding(&[b"UTF-8"], &[1252]);
        assert_eq!((encoding, warning), (TextEncoding::UTF_8, None));
    }

    #[test]
    fn a_name_that_is_not_known_leaves_the_code_page_with_a_warning() {
        let (encoding, warning) = find_encoding(&[b"MACTHAI "], &[850]);
        assert_eq!(encoding.name(), "CP850");
        assert_eq!(
            warning,
            Some(WarningKind::UnsupportedEncoding {
                code: None,
                name: Some("MACTHAI".to_string()),
                decoded_as: "CP850",
            })
        );
    }

    #[test]
    fn a_file_that_says_nothing_is_windows_1252_without_a_warning() {
        assert_eq!(find_encoding(&[], &[]), (TextEncoding::WINDOWS_1252, None));
    }
}
