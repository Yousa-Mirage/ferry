use crate::WarningKind;
use crate::encoding::TextEncoding;

/// Map SAS encoding byte to encoding name (matches C++ implementation);
/// Windows-1252 for a byte that isn't a SAS encoding.
pub fn encoding_name(encoding_byte: u8) -> &'static str {
    sas_encoding_name(encoding_byte).unwrap_or("WINDOWS-1252")
}

/// The SAS encoding `encoding_byte` names, or `None` if it isn't one.
fn sas_encoding_name(encoding_byte: u8) -> Option<&'static str> {
    let name = match encoding_byte {
        // No encoding recorded: what SAS writes by default, read as
        // Windows-1252 like ReadStat (and so haven) does.
        0 => "WINDOWS-1252",
        20 => "UTF-8",
        28 => "US-ASCII",
        29 => "ISO-8859-1",
        30 => "ISO-8859-2",
        31 => "ISO-8859-3",
        32 => "ISO-8859-4",
        33 => "ISO-8859-5",
        34 => "ISO-8859-6",
        35 => "ISO-8859-7",
        36 => "ISO-8859-8",
        37 => "ISO-8859-9",
        38 => "ISO-8859-10",
        39 => "ISO-8859-11",
        40 => "ISO-8859-15",
        // Code pages
        41 => "CP437",
        42 => "CP850",
        43 => "CP852",
        44 => "CP857",
        45 => "CP858",
        46 => "CP862",
        47 => "CP864",
        48 => "CP865",
        49 => "CP866",
        50 => "CP869",
        51 => "CP874",
        52 => "CP921",
        53 => "CP922",
        54 => "CP1129",
        55 => "CP720",
        56 => "CP737",
        57 => "CP775",
        58 => "CP860",
        59 => "CP863",
        60 => "WINDOWS-1250",
        61 => "WINDOWS-1251",
        62 => "WINDOWS-1252",
        63 => "WINDOWS-1253",
        64 => "WINDOWS-1254",
        65 => "WINDOWS-1255",
        66 => "WINDOWS-1256",
        67 => "WINDOWS-1257",
        68 => "WINDOWS-1258",
        69 => "MACROMAN",
        70 => "MACARABIC",
        71 => "MACHEBREW",
        72 => "MACGREEK",
        73 => "MACTHAI",
        75 => "MACTURKISH",
        76 => "MACUKRAINE",
        // Asian encodings
        118 => "CP950", // Traditional Chinese
        119 => "EUC-TW",
        123 => "BIG5-HKSCS",
        125 => "GB18030", // Simplified Chinese
        126 => "CP936",   // Simplified Chinese
        128 => "CP1381",
        134 => "EUC-JP", // Japanese
        136 => "CP932",
        137 => "CP942",
        138 => "CP932",
        140 => "EUC-KR",
        141 => "CP949",
        142 => "CP949",
        163 => "MACICELAND",
        167 => "ISO-2022-JP",
        168 => "ISO-2022-KR",
        169 => "ISO-2022-CN",
        172 => "ISO-2022-CN-EXT",
        205 => "GB18030",
        227 => "ISO-8859-14",
        242 => "ISO-8859-13",
        245 => "MACCROATIAN",
        246 => "MACCYRILLIC",
        247 => "MACROMANIA",
        248 => "SHIFT_JISX0213",
        _ => return None,
    };
    Some(name)
}

/// The encoding to decode the text of a SAS file as, whose header has
/// `encoding_byte`, and whether that is the one it's in.
fn encoding_or_substitute(encoding_byte: u8) -> (TextEncoding, bool) {
    // SAS and the web disagree on what these are.
    match encoding_byte {
        29 => return (TextEncoding::LATIN1, true),
        37 => return (TextEncoding::ISO_8859_9, true),
        39 => return (TextEncoding::ISO_8859_11, true),
        _ => {}
    }
    let Some(name) = sas_encoding_name(encoding_byte) else {
        return (TextEncoding::WINDOWS_1252, false);
    };
    if let Some(encoding) = TextEncoding::for_label(name) {
        return (encoding, true);
    }
    let closest = match name {
        "EUC-TW" => encoding_rs::BIG5,
        "CP1381" | "ISO-2022-CN" | "ISO-2022-CN-EXT" => encoding_rs::GB18030,
        "CP942" | "SHIFT_JISX0213" => encoding_rs::SHIFT_JIS,
        "ISO-2022-KR" => encoding_rs::EUC_KR,
        "MACARABIC" | "MACHEBREW" | "MACTHAI" => encoding_rs::MACINTOSH,
        _ => encoding_rs::WINDOWS_1252,
    };
    (TextEncoding::web(closest), false)
}

/// The encoding to decode the text of a SAS file as, whose header has
/// `encoding_byte`: the closest one if its own can't be decoded.
pub fn encoding(encoding_byte: u8) -> TextEncoding {
    encoding_or_substitute(encoding_byte).0
}

/// The warning for a file in the SAS encoding `encoding_byte`, if its text
/// can't be decoded as that encoding: the byte isn't a SAS encoding, or
/// `encoding` substitutes another for it.
pub(crate) fn unsupported_encoding(encoding_byte: u8) -> Option<WarningKind> {
    let (encoding, exact) = encoding_or_substitute(encoding_byte);
    (!exact).then(|| WarningKind::UnsupportedEncoding {
        code: Some(encoding_byte.into()),
        name: sas_encoding_name(encoding_byte).map(String::from),
        decoded_as: encoding.name(),
    })
}

#[cfg(test)]
mod tests {
    use super::{TextEncoding, WarningKind, encoding, sas_encoding_name, unsupported_encoding};

    #[test]
    fn only_these_sas_encodings_are_decoded_as_another() {
        let substituted = (0..=u8::MAX).filter(|&byte| {
            sas_encoding_name(byte).is_some() && unsupported_encoding(byte).is_some()
        });
        let names: Vec<_> = substituted.filter_map(sas_encoding_name).collect();
        assert_eq!(
            names,
            [
                "CP921",
                "CP922",
                "CP1129",
                "CP720",
                "MACARABIC",
                "MACHEBREW",
                "MACTHAI",
                "EUC-TW",
                "CP1381",
                "CP942",
                "ISO-2022-KR",
                "ISO-2022-CN",
                "ISO-2022-CN-EXT",
                "SHIFT_JISX0213",
            ]
        );
    }

    #[test]
    fn a_substituted_sas_encoding_is_warned_about_with_what_it_was_decoded_as() {
        assert_eq!(
            unsupported_encoding(70),
            Some(WarningKind::UnsupportedEncoding {
                code: Some(70),
                name: Some("MACARABIC".to_string()),
                decoded_as: "macintosh",
            })
        );
    }

    #[test]
    fn an_unknown_sas_encoding_is_warned_about_and_decoded_as_windows_1252() {
        assert_eq!(encoding(99), TextEncoding::WINDOWS_1252);
        assert_eq!(
            unsupported_encoding(99),
            Some(WarningKind::UnsupportedEncoding {
                code: Some(99),
                name: None,
                decoded_as: "windows-1252",
            })
        );
    }
}
