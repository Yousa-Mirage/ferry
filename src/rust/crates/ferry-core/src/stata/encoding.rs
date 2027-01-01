use crate::encoding::TextEncoding;

pub fn default_encoding(ds_format: u16) -> TextEncoding {
    if ds_format >= 118 {
        TextEncoding::UTF_8
    } else {
        TextEncoding::WINDOWS_1252
    }
}

/// The encoding to decode the formats of variables in, if the text of the file is
/// in `encoding`: they start with the `%` of ASCII, whatever it is there.
pub fn of_formats(encoding: TextEncoding) -> TextEncoding {
    if encoding.is_ascii(b"%") {
        encoding
    } else {
        TextEncoding::UTF_8
    }
}

pub fn decode_string(bytes: &[u8], encoding: TextEncoding) -> String {
    crate::text_utils::decode_field(bytes, encoding)
}
