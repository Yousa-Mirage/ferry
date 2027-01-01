use crate::ScanOptions;
use crate::diagnostics::{DateTally, TextTally};
use crate::encoding::TextEncoding;
use crate::error::{ReadError, ReadResult};
use crate::output::{
    BatchDiagnostics, Batches, OutputColumn, RowDecoder, TextDecoder, select_columns,
};
use crate::parallel::FixedRows;
use crate::sas::columns::{time_column, time_kind};
use crate::sas::error::Error;
use crate::source::{ReadSource, read_bytes};
use crate::text_utils::{first_8_bytes, trim_trailing_pad};
use crate::variables::VariableMetadata;
use arrow_array::types::Float64Type;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::sync::Arc;

const LINE_LEN: usize = 80;
const NAMESTR_SIZE: usize = 140;

const XPT_COL_TYPE_CHR: u16 = 2;

// ────────────────────────────────────────────────────────────────
// Public types
// ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub enum XptColumnType {
    Numeric,
    Character,
}

#[derive(Debug, Clone)]
pub struct XptColumn {
    pub name: String,
    pub label: String,
    pub format: String,
    pub col_type: XptColumnType,
    pub storage_width: usize,
    /// Byte offset of this column within a row of the full (unprojected) file.
    pub row_offset: usize,
}

impl XptColumn {
    /// Its label, if it has one.
    fn label(&self) -> Option<&str> {
        Some(self.label.as_str()).filter(|label| !label.is_empty())
    }
}

#[derive(Debug)]
pub struct XptMetadata {
    pub file_label: String,
    pub columns: Vec<XptColumn>,
    /// What the file says about each of `columns`.
    pub table: Vec<VariableMetadata>,
    pub row_length: usize,
    /// The number of rows, if the file records it: only v8 files do, and not
    /// all of them.
    pub row_count: Option<usize>,
    pub data_offset: u64,
    /// What the text is decoded as.
    pub encoding: TextEncoding,
}

// ────────────────────────────────────────────────────────────────
// Low-level helpers
// ────────────────────────────────────────────────────────────────

fn bytes_to_string(bytes: &[u8], encoding: TextEncoding) -> String {
    crate::text_utils::decode_field(trim_trailing_pad(bytes), encoding)
}

fn read_line(reader: &mut impl Read) -> ReadResult<[u8; LINE_LEN]> {
    let mut buf = [0u8; LINE_LEN];
    reader.read_exact(&mut buf)?;
    Ok(buf)
}

fn parse_5digit(bytes: &[u8]) -> ReadResult<usize> {
    let s = std::str::from_utf8(bytes)
        .map_err(|_| Error::Parse("invalid UTF-8 in header".to_string()))?;
    let number = s.trim().parse::<usize>();
    Ok(number.map_err(|_| Error::Parse(format!("bad number {s:?}")))?)
}

// Header record format: "HEADER RECORD*******<8s> HEADER RECORD!!!!!!!"
// followed by six %05d fields. The prefix is exactly 48 bytes:
// "HEADER RECORD*******" (20) + name (7-8 chars padded to 8) + " HEADER RECORD!!!!!!!" (20).
// num1=[48..53), num2=[53..58), num3=[58..63), ...
fn header_num1(record: &[u8; LINE_LEN]) -> ReadResult<usize> {
    parse_5digit(&record[48..53])
}

fn header_num2(record: &[u8; LINE_LEN]) -> ReadResult<usize> {
    parse_5digit(&record[53..58])
}

/// The row count in a v8 observation header, in the 15 characters after the
/// prefix. Some writers leave it blank or 0: it's unknown then.
fn recorded_row_count(record: &[u8; LINE_LEN]) -> Option<usize> {
    let count = std::str::from_utf8(&record[48..63]).ok()?;
    count.trim().parse().ok().filter(|&count| count > 0)
}

fn detect_version(record: &[u8; LINE_LEN]) -> ReadResult<u8> {
    // bytes 20-27 hold the 8-char record name (e.g. "LIBRARY ", "LIBV8   ")
    if record[20..].starts_with(b"LIBRARY") {
        Ok(5)
    } else if record[20..].starts_with(b"LIBV8") {
        Ok(8)
    } else {
        Err(Error::InvalidMagicNumber.into())
    }
}

// ────────────────────────────────────────────────────────────────
// namestr parsing
// ────────────────────────────────────────────────────────────────

// namestr layout (packed, big-endian integers):
//   0: ntype  u16    – 1=num, 2=char
//   2: nhfun  u16
//   4: nlng   u16    – storage width (bytes)
//   6: nvar0  u16
//   8: nname  [u8;8] – short name (always present)
//  16: nlabel [u8;40]– variable label
//  56: nform  [u8;8] – format name
//  64: nfl    u16    – format width
//  66: nfd    u16    – format decimals
//  68: nfj    u16    – justification (0=left, 1=right)
//  70: nfill  [u8;2]
//  72: niform [u8;8] – informat name
//  80: nifl   u16
//  82: nifd   u16
//  84: npos   u32
//  88: longname [u8;32] – long name (v8)
// 120: labeln u16
// 122: rest   [u8;18]
// = 140 bytes total
fn parse_namestr(buf: &[u8], version: u8, encoding: TextEncoding) -> XptColumn {
    debug_assert!(buf.len() >= NAMESTR_SIZE);

    let ntype = u16::from_be_bytes([buf[0], buf[1]]);
    let nlng = u16::from_be_bytes([buf[4], buf[5]]) as usize;

    let name = if version >= 8 {
        bytes_to_string(&buf[88..120], encoding)
    } else {
        bytes_to_string(&buf[8..16], encoding)
    };
    let label = bytes_to_string(&buf[16..56], encoding);
    let format_name = bytes_to_string(&buf[56..64], encoding);
    let nfl = u16::from_be_bytes([buf[64], buf[65]]) as usize;
    let nfd = u16::from_be_bytes([buf[66], buf[67]]) as usize;

    // Like ReadStat (and so haven): a width or decimals without a name still
    // make a format, and a width alone ends in a period, e.g. "BEST12." and
    // "12.".
    let format = if nfd > 0 {
        format!("{}{}.{}", format_name, nfl, nfd)
    } else if nfl > 0 {
        format!("{}{}.", format_name, nfl)
    } else {
        format_name
    };

    let col_type = if ntype == XPT_COL_TYPE_CHR {
        XptColumnType::Character
    } else {
        XptColumnType::Numeric
    };

    XptColumn {
        name,
        label,
        format,
        col_type,
        storage_width: nlng,
        row_offset: 0,
    }
}

// ────────────────────────────────────────────────────────────────
// Label-section handlers (v8/v9)
// ────────────────────────────────────────────────────────────────

// LABELV8: each entry is [index u16, name_len u16, label_len u16] + bytes
fn read_labels_v8(
    reader: &mut (impl Read + Seek),
    columns: &mut [XptColumn],
    label_count: usize,
    encoding: TextEncoding,
) -> ReadResult<()> {
    for _ in 0..label_count {
        let mut hdr = [0u8; 6];
        reader.read_exact(&mut hdr)?;
        let index = u16::from_be_bytes([hdr[0], hdr[1]]) as usize;
        let name_len = u16::from_be_bytes([hdr[2], hdr[3]]) as usize;
        let label_len = u16::from_be_bytes([hdr[4], hdr[5]]) as usize;

        let mut payload = vec![0u8; name_len + label_len];
        reader.read_exact(&mut payload)?;

        if index > 0 && index <= columns.len() {
            let col = &mut columns[index - 1];
            if name_len > 0 {
                col.name = bytes_to_string(&payload[..name_len], encoding);
            }
            if label_len > 0 {
                col.label = bytes_to_string(&payload[name_len..], encoding);
            }
        }
    }
    align_to_record(reader)?;
    Ok(())
}

// LABELV9: each entry is [index, name_len, label_len, format_len, informat_len] u16 + bytes
fn read_labels_v9(
    reader: &mut (impl Read + Seek),
    columns: &mut [XptColumn],
    label_count: usize,
    encoding: TextEncoding,
) -> ReadResult<()> {
    for _ in 0..label_count {
        let mut hdr = [0u8; 10];
        reader.read_exact(&mut hdr)?;
        let index = u16::from_be_bytes([hdr[0], hdr[1]]) as usize;
        let name_len = u16::from_be_bytes([hdr[2], hdr[3]]) as usize;
        let label_len = u16::from_be_bytes([hdr[4], hdr[5]]) as usize;
        let format_len = u16::from_be_bytes([hdr[6], hdr[7]]) as usize;
        let informat_len = u16::from_be_bytes([hdr[8], hdr[9]]) as usize;

        let total = name_len + label_len + format_len + informat_len;
        let mut payload = vec![0u8; total];
        reader.read_exact(&mut payload)?;

        if index > 0 && index <= columns.len() {
            let col = &mut columns[index - 1];
            if name_len > 0 {
                col.name = bytes_to_string(&payload[..name_len], encoding);
            }
            if label_len > 0 {
                col.label = bytes_to_string(&payload[name_len..name_len + label_len], encoding);
            }
            if format_len > 0 {
                let format = &payload[name_len + label_len..name_len + label_len + format_len];
                col.format = bytes_to_string(format, encoding);
            }
        }
    }
    align_to_record(reader)?;
    Ok(())
}

fn align_to_record(reader: &mut (impl Read + Seek)) -> ReadResult<()> {
    let pos = reader.stream_position()?;
    let rem = (pos % LINE_LEN as u64) as usize;
    if rem != 0 {
        reader.seek(SeekFrom::Current((LINE_LEN - rem) as i64))?;
    }
    Ok(())
}

// ────────────────────────────────────────────────────────────────
// Metadata parsing (public)
// ────────────────────────────────────────────────────────────────

/// What a file says about its data, without reading it. Files don't say what
/// encoding their text is in: it is read in `encoding`, or else in UTF-8.
pub fn read_xpt_metadata(
    source: &dyn ReadSource,
    encoding: Option<TextEncoding>,
) -> ReadResult<XptMetadata> {
    let encoding = encoding.unwrap_or(TextEncoding::UTF_8);
    let file = source.open_reader()?;
    let mut r = BufReader::new(file);

    // 1. LIBRARY/LIBV8 header
    let rec = read_line(&mut r)?;
    let version = detect_version(&rec)?;

    // 2. SAS library name record (skip)
    read_line(&mut r)?;

    // 3. Timestamp record (skip)
    read_line(&mut r)?;

    // 4. MEMBER/MEMBV8 header
    read_line(&mut r)?;

    // 5. DSCRPTR/DSCPTV8 header
    read_line(&mut r)?;

    // 6. Table name record (skip)
    read_line(&mut r)?;

    // 7. File label record — label at bytes 32..72
    let rec = read_line(&mut r)?;
    let file_label = bytes_to_string(&rec[32..72], encoding);

    // 8. NAMESTR/NAMSTV8 header — var_count in num2 field
    let rec = read_line(&mut r)?;
    let var_count = header_num2(&rec)?;

    // 9. Variable namestr records (padded to 80-byte boundary)
    let namestr_bytes = var_count * NAMESTR_SIZE;
    let namestr_padded = namestr_bytes.div_ceil(LINE_LEN) * LINE_LEN;
    let namestr_buf = read_bytes(&mut r, namestr_padded)?;

    let mut columns: Vec<XptColumn> = (0..var_count)
        .map(|i| parse_namestr(&namestr_buf[i * NAMESTR_SIZE..], version, encoding))
        .collect();
    let mut running_offset = 0usize;
    for c in columns.iter_mut() {
        c.row_offset = running_offset;
        running_offset += c.storage_width;
    }

    // 10. OBS / LABEL header (v8 may have label records before OBS)
    let mut row_count = None;
    if version >= 8 {
        let mut rec = read_line(&mut r)?;
        if rec[20..].starts_with(b"LABELV8") {
            let count = header_num1(&rec)?;
            read_labels_v8(&mut r, &mut columns, count, encoding)?;
            rec = read_line(&mut r)?; // OBSV8
        } else if rec[20..].starts_with(b"LABELV9") {
            let count = header_num1(&rec)?;
            read_labels_v9(&mut r, &mut columns, count, encoding)?;
            rec = read_line(&mut r)?; // OBSV8
        }
        // else it's already OBSV8 — nothing more to read
        row_count = recorded_row_count(&rec);
    } else {
        // v5: OBS header
        read_line(&mut r)?;
    }

    let data_offset = r.stream_position()?;

    let row_length: usize = columns.iter().map(|c| c.storage_width).sum();
    let table = columns
        .iter()
        .map(|column| VariableMetadata {
            name: column.name.clone(),
            label: column.label().map(str::to_string),
            format: Some(column.format.clone()).filter(|format| !format.is_empty()),
            is_string: column.col_type == XptColumnType::Character,
            ..VariableMetadata::default()
        })
        .collect();

    Ok(XptMetadata {
        file_label,
        columns,
        table,
        row_length,
        row_count,
        data_offset,
        encoding,
    })
}

// ────────────────────────────────────────────────────────────────
// IBM XPORT → IEEE 754 double conversion
//
// IBM format (big-endian, 8 bytes):
//   byte 0: sign(1) | exponent(7, excess-64)
//   bytes 1-7: 56-bit hex mantissa (big-endian)
//   value = (-1)^sign × mantissa × 2^(4×exponent − 312)
//   where mantissa is the 56-bit integer from bytes 1-7.
//
// Missing values: bytes 1..width are all zero and byte 0 isn't. It says which
//   missing value it is ('.', 'A'–'Z', '_', or 0x6D for the last one in what
//   SAS writes), but any other one is a missing value too, as in SAS's own
//   code to read the format (technical note TS-140).
// ────────────────────────────────────────────────────────────────

/// The number of an XPORT field: its bytes, padded with zeros to 8.
#[inline]
fn decode_xpt_numeric(field: &[u8]) -> Option<f64> {
    ibm_to_f64(u64::from_be_bytes(first_8_bytes(field)))
}

/// The largest number of the format, but for its sign. It is how ReadStat (and
/// haven) write infinity and what is too large for it.
const LARGEST: u64 = u64::MAX >> 1;

#[inline]
fn ibm_to_f64(bits: u64) -> Option<f64> {
    const SIGN: u64 = 1 << 63;
    // At the top of the word, so that its leading zeros are the mantissa's.
    let mantissa = bits << 8;
    if mantissa == 0 {
        return (bits == 0).then_some(0.0);
    }
    if bits | SIGN == LARGEST | SIGN {
        return Some(f64::INFINITY.copysign(f64::from_bits(bits)));
    }
    let zeros = u64::from(mantissa.leading_zeros());
    // The leading 1 is bit k = 55 - zeros of the 56-bit integer, so the value
    // is 1.fraction × 2^(k + 4×exponent − 312). With f64's bias of 1023 that
    // is an exponent from 711 to 1274, which f64 has.
    let exponent = 4 * (bits >> 56 & 0x7F) + (55 + 1023 - 312) - zeros;
    // The bits below the leading 1; any that f64 has no room for are cut off,
    // as in ReadStat.
    let fraction = mantissa << zeros << 1 >> 12;
    Some(f64::from_bits(bits & SIGN | exponent << 52 | fraction))
}

// ────────────────────────────────────────────────────────────────
// Data
// ────────────────────────────────────────────────────────────────

/// The rows `opts` asks for. Transport files have no value labels, and only
/// SAS can tell their special missing values apart: all read as null.
pub(crate) fn batches(source: Arc<dyn ReadSource>, opts: &ScanOptions) -> ReadResult<Batches> {
    let meta = read_xpt_metadata(source.as_ref(), opts.text_encoding)?;
    let names: Vec<&str> = meta.columns.iter().map(|c| c.name.as_str()).collect();
    let columns = select_columns(&names, opts)?
        .into_iter()
        .map(|i| {
            output_column(i, &meta.columns[i], meta.encoding, opts)
                .with_label(meta.columns[i].label())
        })
        .collect();
    let rows = opts.row_range(count_rows(source.as_ref(), &meta)?);
    let fixed = FixedRows {
        source,
        data_start: meta.data_offset,
        decoder: RowDecoder::new(columns, meta.row_length),
    };
    Ok(fixed.batches(rows, opts.batch_rows(meta.row_length), opts.thread_count()))
}

/// How many rows the file has. If it doesn't record it, that depends on where
/// the data ends. It's padded with spaces to a whole record, so with less than
/// a record: rows of spaces that start there are taken for padding, and all
/// rows before are data, of spaces or not.
fn count_rows(source: &dyn ReadSource, meta: &XptMetadata) -> ReadResult<usize> {
    let row_len = meta.row_length;
    let data_len = source.byte_len()?.saturating_sub(meta.data_offset) as usize;
    let Some(rows) = data_len.checked_div(row_len) else {
        return Ok(0);
    };
    if let Some(recorded) = meta.row_count {
        if recorded > rows {
            return Err(ReadError::MissingRows(recorded as u64));
        }
        return Ok(recorded);
    }
    let certain = data_len
        .saturating_sub(LINE_LEN - 1)
        .div_ceil(row_len)
        .min(rows);
    let mut unsure = vec![0; (rows - certain) * row_len]; // less than a record
    let mut reader = source.open_reader()?;
    reader.seek(SeekFrom::Start(
        meta.data_offset + (certain * row_len) as u64,
    ))?;
    reader.read_exact(&mut unsure)?;
    let last = unsure.iter().rposition(|&b| b != b' ');
    Ok(certain + last.map_or(0, |last| last / row_len + 1))
}

/// Column `i` of the file, whose text is in `encoding`.
fn output_column(
    i: usize,
    column: &XptColumn,
    encoding: TextEncoding,
    opts: &ScanOptions,
) -> OutputColumn {
    let name = column.name.as_str();
    let field = column.row_offset..column.row_offset + column.storage_width;
    if column.col_type == XptColumnType::Character {
        let null_if_empty = opts.missing_string_as_null;
        let diagnostics = opts.diagnostics.clone();
        let tally_name = column.name.clone();
        let new_tally = move |_: BatchDiagnostics| {
            TextTally::new(diagnostics.as_ref(), i, &tally_name, encoding)
        };
        return OutputColumn::text(name, field, trim_trailing_pad, new_tally, move || {
            let mut text = TextDecoder::new(encoding);
            move |cell, out| {
                let cell = text.up_to_nul(trim_trailing_pad(cell));
                match text.decode(cell) {
                    "" if null_if_empty => out.append_null(),
                    value => out.append_value(value),
                }
                text.take_flaws()
            }
        });
    }
    let read = decode_xpt_numeric;
    match time_kind(&column.format).filter(|_| opts.convert_dates) {
        Some(kind) => {
            let diagnostics = opts.diagnostics.clone();
            let tally_name = column.name.clone();
            let new_tally =
                move |_: BatchDiagnostics| DateTally::new(diagnostics.as_ref(), i, &tally_name);
            time_column(name, field, kind, new_tally, read)
        }
        None => OutputColumn::values::<Float64Type>(name, field, read),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::fixture;
    use crate::output::test_utils;
    use crate::source::{InMemorySource, LocalFileSource};

    #[test]
    fn projected_columns_match_full_read() {
        let Some(path) = fixture("sas/xpt/sample.xpt") else {
            return;
        };
        let read = |columns: Option<Vec<String>>| {
            let opts = ScanOptions {
                columns,
                ..ScanOptions::default()
            };
            batches(Arc::new(LocalFileSource::new(&path)), &opts).unwrap()
        };
        let schema = read(None).schema();
        let full = test_utils::rows(read(None));
        for (i, field) in schema.fields().iter().enumerate() {
            let one = test_utils::rows(read(Some(vec![field.name().clone()])));
            let expected: Vec<_> = full.iter().map(|row| vec![row[i].clone()]).collect();
            assert_eq!(one, expected, "{}", field.name());
        }
    }

    /// The rows counted in a file whose data is `data`, in rows of 4 bytes.
    fn count(data: &[u8]) -> usize {
        count_with(data, 4, None).unwrap()
    }

    /// The rows counted in a file whose data is `data`, in rows of
    /// `row_length` bytes, and whose header records `row_count` rows.
    fn count_with(data: &[u8], row_length: usize, row_count: Option<usize>) -> ReadResult<usize> {
        let meta = XptMetadata {
            file_label: String::new(),
            columns: Vec::new(),
            table: Vec::new(),
            row_length,
            row_count,
            data_offset: 0,
            encoding: TextEncoding::UTF_8,
        };
        count_rows(&InMemorySource::new(data.to_vec()), &meta)
    }

    #[test]
    fn a_first_byte_alone_is_a_missing_value() {
        for first in [b'.', b'_', b'A', b'Z', 0x6D, 0x80] {
            assert_eq!(decode_xpt_numeric(&[first, 0, 0, 0, 0, 0, 0, 0]), None);
            assert_eq!(decode_xpt_numeric(&[first, 0, 0]), None);
        }
        assert_eq!(decode_xpt_numeric(&[0; 8]), Some(0.0));
        assert_eq!(
            decode_xpt_numeric(&[0x41, 0x10, 0, 0, 0, 0, 0, 0]),
            Some(1.0)
        );
    }

    #[test]
    fn rows_of_spaces_at_the_end_are_padding() {
        assert_eq!(count(b"abcd    efgh          "), 3);
        assert_eq!(count(&[&b"abcd"[..], &[b' '; 76]].concat()), 1);
        assert_eq!(count(b""), 0);
    }

    #[test]
    fn rows_of_spaces_before_the_last_record_are_data() {
        // The padding is 79 bytes at most, so the row at byte 80 is data.
        assert_eq!(count(&[&b"abcd"[..], &[b' '; 156]].concat()), 21);
        // A record of padding alone would not have been written.
        assert_eq!(count(&[b' '; 80]), 1);
    }

    #[test]
    fn rows_of_spaces_longer_than_a_record_are_not_padding() {
        assert_eq!(count_with(&[b' '; 240], 80, None).unwrap(), 3);
        // The last 60 bytes are padding.
        assert_eq!(count_with(&[b' '; 240], 90, None).unwrap(), 2);
    }

    #[test]
    fn a_recorded_row_count_includes_rows_of_spaces() {
        let data = [&b"abcd"[..], &[b' '; 76]].concat();
        assert_eq!(count_with(&data, 4, Some(3)).unwrap(), 3);
    }

    #[test]
    fn fewer_rows_than_recorded_are_an_error() {
        assert!(count_with(&[b'a'; 80], 4, Some(21)).is_err());
    }

    #[test]
    fn a_blank_or_zero_recorded_row_count_is_unknown() {
        let header = |count: &str| {
            let mut record = [b' '; LINE_LEN];
            record[48..63].copy_from_slice(count.as_bytes());
            recorded_row_count(&record)
        };
        assert_eq!(header("000000000000012"), Some(12));
        assert_eq!(header("             12"), Some(12));
        assert_eq!(header("000000000000000"), None);
        assert_eq!(header("               "), None);
    }

    #[test]
    fn numbers_are_converted_from_ibm_format() {
        // Examples of the format's specification (SAS TS-140).
        let number = |bytes: [u8; 8]| decode_xpt_numeric(&bytes);
        assert_eq!(number([0x41, 0x10, 0, 0, 0, 0, 0, 0]), Some(1.0));
        assert_eq!(number([0xC1, 0x10, 0, 0, 0, 0, 0, 0]), Some(-1.0));
        assert_eq!(number([0x42, 0x64, 0, 0, 0, 0, 0, 0]), Some(100.0));
        assert_eq!(number([0; 8]), Some(0.0));
    }

    #[test]
    fn numbers_of_any_size_are_their_mantissa_times_a_power_of_16() {
        // Mantissas with every number of leading zeros, and every exponent.
        // f64 represents all of these exactly, once the mantissa has 53 bits.
        let mut random = 0x2545_F491_4F6C_DD1D_u64;
        for exponent in 0..=127_u8 {
            for size in 1..=56 {
                random = random
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1);
                let mantissa = (random >> 8 | 1 << 55) >> (56 - size);
                let cut_off = (1 << size.max(53) >> 53) - 1;
                let power = 4 * i32::from(exponent) - 312;
                let expected = (mantissa & !cut_off) as f64 * 2_f64.powi(power);
                for (sign, expected) in [(0, expected), (0x80, -expected)] {
                    let mut bytes = mantissa.to_be_bytes();
                    bytes[0] = sign | exponent;
                    assert_eq!(decode_xpt_numeric(&bytes), Some(expected), "{bytes:x?}");
                }
            }
        }
    }

    #[test]
    fn shorter_numbers_are_padded_with_zeros() {
        for bytes in [[0xC1, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF], [0; 8]] {
            for width in 0..=8 {
                let mut padded = [0; 8];
                padded[..width].copy_from_slice(&bytes[..width]);
                let (short, padded) = (&bytes[..width], &padded);
                assert_eq!(decode_xpt_numeric(short), decode_xpt_numeric(padded));
            }
        }
    }

    #[test]
    fn dates_are_read_as_stored_numbers_if_asked() {
        use crate::output::RowDecoder;
        use crate::times::TimeKind;
        use arrow_array::cast::AsArray;
        use arrow_array::types::Float64Type;

        let column = XptColumn {
            name: "d".to_string(),
            label: String::new(),
            format: "DATE9.".to_string(),
            col_type: XptColumnType::Numeric,
            storage_width: 8,
            row_offset: 0,
        };
        // 21000.5 days since 1960: 30 June 2017 and half a day.
        let row = [0x44, 0x52, 0x08, 0x80, 0, 0, 0, 0];
        let read = |convert_dates| {
            let opts = ScanOptions {
                convert_dates,
                ..ScanOptions::default()
            };
            let decoder = RowDecoder::new(
                vec![output_column(0, &column, TextEncoding::UTF_8, &opts)],
                8,
            );
            let mut batch = decoder.reporting_batch(1, None);
            batch.push(&row);
            let batch = batch.finish().unwrap();
            let kind = TimeKind::of_field(batch.schema().field(0));
            (kind, batch.column(0).as_primitive::<Float64Type>().value(0))
        };
        assert_eq!(read(true), (Some(TimeKind::Date), 17_347.0));
        assert_eq!(read(false), (None, 21_000.5));
    }

    #[test]
    fn the_largest_numbers_stand_for_infinity() {
        let mut bytes = [0xFF; 8];
        assert_eq!(decode_xpt_numeric(&bytes), Some(f64::NEG_INFINITY));
        bytes[0] = 0x7F;
        assert_eq!(decode_xpt_numeric(&bytes), Some(f64::INFINITY));
        bytes[7] = 0xFE;
        assert!(decode_xpt_numeric(&bytes).is_some_and(f64::is_finite));
    }
}
