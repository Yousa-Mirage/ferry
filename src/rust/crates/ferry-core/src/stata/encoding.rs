use crate::encoding::TextEncoding;

pub fn default_encoding(ds_format: u16) -> TextEncoding {
    if ds_format >= 118 {
        TextEncoding::UTF_8
    } else {
        TextEncoding::WINDOWS_1252
    }
}

pub fn decode_string(bytes: &[u8], encoding: TextEncoding) -> String {
    crate::text_utils::decode_field(bytes, encoding)
}
