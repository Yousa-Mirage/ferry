use crate::diagnostics::InvalidTextTally;
use crate::output::{
    select_columns, Batches, OutputColumn, ReadError, ReadResult, RowDecoder, TextDecoder,
};
use crate::parallel::FixedRows;
use crate::sas::columns::{sas_date_to_days, sas_datetime_to_micros, sas_time_to_nanos, TimeKind};
use crate::source::ReadSource;
use crate::text_utils::trim_trailing_pad;
use crate::variables::VariableMetadata;
use crate::ScanOptions;
use arrow_array::types::{Date32Type, Float64Type, Time64NanosecondType, TimestampMicrosecondType};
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

#[derive(Debug)]
pub struct XptMetadata {
    pub version: u8,
    pub table_name: String,
    pub file_label: String,
    pub columns: Vec<XptColumn>,
    /// What the file says about each of `columns`.
    pub table: Vec<VariableMetadata>,
    pub row_length: usize,
    /// The number of rows, if the file records it: only v8 files do, and not
    /// all of them.
    pub row_count: Option<usize>,
    pub data_offset: u64,
}

// ────────────────────────────────────────────────────────────────
// Low-level helpers
// ────────────────────────────────────────────────────────────────

fn bytes_to_string(bytes: &[u8]) -> String {
    crate::text_utils::decode_field(trim_trailing_pad(bytes), encoding_rs::UTF_8)
}

fn read_line(reader: &mut impl Read) -> ReadResult<[u8; LINE_LEN]> {
    let mut buf = [0u8; LINE_LEN];
    reader
        .read_exact(&mut buf)
        .map_err(|e| ReadError::Message(format!("XPT read error: {e}")))?;
    Ok(buf)
}

fn parse_5digit(bytes: &[u8]) -> ReadResult<usize> {
    let s = std::str::from_utf8(bytes)
        .map_err(|_| ReadError::Message("XPT: invalid UTF-8 in header".to_string()))?;
    s.trim()
        .parse::<usize>()
        .map_err(|_| ReadError::Message(format!("XPT: bad number {:?}", s)))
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
        Err(ReadError::Message(format!(
            "Not a SAS XPORT file (got {:?})",
            bytes_to_string(&record[20..28])
        )))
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
fn parse_namestr(buf: &[u8], version: u8) -> XptColumn {
    debug_assert!(buf.len() >= NAMESTR_SIZE);

    let ntype = u16::from_be_bytes([buf[0], buf[1]]);
    let nlng = u16::from_be_bytes([buf[4], buf[5]]) as usize;

    let name = if version >= 8 {
        bytes_to_string(&buf[88..120])
    } else {
        bytes_to_string(&buf[8..16])
    };
    let label = bytes_to_string(&buf[16..56]);
    let format_name = bytes_to_string(&buf[56..64]);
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
) -> ReadResult<()> {
    for _ in 0..label_count {
        let mut hdr = [0u8; 6];
        reader
            .read_exact(&mut hdr)
            .map_err(|e| ReadError::Message(format!("XPT LABELV8 read: {e}")))?;
        let index = u16::from_be_bytes([hdr[0], hdr[1]]) as usize;
        let name_len = u16::from_be_bytes([hdr[2], hdr[3]]) as usize;
        let label_len = u16::from_be_bytes([hdr[4], hdr[5]]) as usize;

        let mut payload = vec![0u8; name_len + label_len];
        reader
            .read_exact(&mut payload)
            .map_err(|e| ReadError::Message(format!("XPT LABELV8 payload: {e}")))?;

        if index > 0 && index <= columns.len() {
            let col = &mut columns[index - 1];
            if name_len > 0 {
                col.name = bytes_to_string(&payload[..name_len]);
            }
            if label_len > 0 {
                col.label = bytes_to_string(&payload[name_len..]);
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
) -> ReadResult<()> {
    for _ in 0..label_count {
        let mut hdr = [0u8; 10];
        reader
            .read_exact(&mut hdr)
            .map_err(|e| ReadError::Message(format!("XPT LABELV9 read: {e}")))?;
        let index = u16::from_be_bytes([hdr[0], hdr[1]]) as usize;
        let name_len = u16::from_be_bytes([hdr[2], hdr[3]]) as usize;
        let label_len = u16::from_be_bytes([hdr[4], hdr[5]]) as usize;
        let format_len = u16::from_be_bytes([hdr[6], hdr[7]]) as usize;
        let informat_len = u16::from_be_bytes([hdr[8], hdr[9]]) as usize;

        let total = name_len + label_len + format_len + informat_len;
        let mut payload = vec![0u8; total];
        reader
            .read_exact(&mut payload)
            .map_err(|e| ReadError::Message(format!("XPT LABELV9 payload: {e}")))?;

        if index > 0 && index <= columns.len() {
            let col = &mut columns[index - 1];
            if name_len > 0 {
                col.name = bytes_to_string(&payload[..name_len]);
            }
            if label_len > 0 {
                col.label = bytes_to_string(&payload[name_len..name_len + label_len]);
            }
            if format_len > 0 {
                col.format = bytes_to_string(
                    &payload[name_len + label_len..name_len + label_len + format_len],
                );
            }
        }
    }
    align_to_record(reader)?;
    Ok(())
}

fn align_to_record(reader: &mut (impl Read + Seek)) -> ReadResult<()> {
    let pos = reader
        .stream_position()
        .map_err(|e| ReadError::Message(format!("XPT seek: {e}")))?;
    let rem = (pos % LINE_LEN as u64) as usize;
    if rem != 0 {
        reader
            .seek(SeekFrom::Current((LINE_LEN - rem) as i64))
            .map_err(|e| ReadError::Message(format!("XPT align seek: {e}")))?;
    }
    Ok(())
}

// ────────────────────────────────────────────────────────────────
// Metadata parsing (public)
// ────────────────────────────────────────────────────────────────

/// What a file says about its data, without reading it.
pub fn read_xpt_metadata(source: &dyn ReadSource) -> ReadResult<XptMetadata> {
    let file = source
        .open_reader()
        .map_err(|e| ReadError::Message(format!("XPT open: {e}")))?;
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

    // 6. Table name record — name at bytes 8..16 (v5) or 8..40 (v8)
    let rec = read_line(&mut r)?;
    let table_name = if version >= 8 {
        bytes_to_string(&rec[8..40])
    } else {
        bytes_to_string(&rec[8..16])
    };

    // 7. File label record — label at bytes 32..72
    let rec = read_line(&mut r)?;
    let file_label = bytes_to_string(&rec[32..72]);

    // 8. NAMESTR/NAMSTV8 header — var_count in num2 field
    let rec = read_line(&mut r)?;
    let var_count = header_num2(&rec)?;

    // 9. Variable namestr records (padded to 80-byte boundary)
    let namestr_bytes = var_count * NAMESTR_SIZE;
    let namestr_padded = namestr_bytes.div_ceil(LINE_LEN) * LINE_LEN;
    let mut namestr_buf = vec![0u8; namestr_padded];
    r.read_exact(&mut namestr_buf)
        .map_err(|e| ReadError::Message(format!("XPT namestr read: {e}")))?;

    let mut columns: Vec<XptColumn> = (0..var_count)
        .map(|i| parse_namestr(&namestr_buf[i * NAMESTR_SIZE..], version))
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
        let name = bytes_to_string(&rec[20..28]);
        if name.starts_with("LABELV8") {
            let count = header_num1(&rec)?;
            read_labels_v8(&mut r, &mut columns, count)?;
            rec = read_line(&mut r)?; // OBSV8
        } else if name.starts_with("LABELV9") {
            let count = header_num1(&rec)?;
            read_labels_v9(&mut r, &mut columns, count)?;
            rec = read_line(&mut r)?; // OBSV8
        }
        // else it's already OBSV8 — nothing more to read
        row_count = recorded_row_count(&rec);
    } else {
        // v5: OBS header
        read_line(&mut r)?;
    }

    let data_offset = r
        .stream_position()
        .map_err(|e| ReadError::Message(format!("XPT seek: {e}")))?;

    let row_length: usize = columns.iter().map(|c| c.storage_width).sum();
    let table = columns
        .iter()
        .map(|column| VariableMetadata {
            name: column.name.clone(),
            label: Some(column.label.clone()).filter(|label| !label.is_empty()),
            format: Some(column.format.clone()).filter(|format| !format.is_empty()),
            is_string: column.col_type == XptColumnType::Character,
            ..VariableMetadata::default()
        })
        .collect();

    Ok(XptMetadata {
        version,
        table_name,
        file_label,
        columns,
        table,
        row_length,
        row_count,
        data_offset,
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

fn is_xpt_missing(bytes: &[u8]) -> bool {
    matches!(bytes, [first, rest @ ..] if *first != 0 && rest.iter().all(|&b| b == 0))
}

fn xpt_to_f64(xport: &[u8; 8]) -> Option<f64> {
    if is_xpt_missing(xport) {
        return None;
    }

    // The largest number of the format is how ReadStat (and haven) write
    // infinity and what is too large for it.
    if xport[0] & 0x7F == 0x7F && xport[1..] == [0xFF; 7] {
        return Some(if xport[0] == 0xFF {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        });
    }

    let sign = (xport[0] >> 7) as u64;
    let ibm_exp = (xport[0] & 0x7F) as i32;

    // 56-bit mantissa from bytes 1–7 (big-endian)
    let mantissa: u64 = ((xport[1] as u64) << 48)
        | ((xport[2] as u64) << 40)
        | ((xport[3] as u64) << 32)
        | ((xport[4] as u64) << 24)
        | ((xport[5] as u64) << 16)
        | ((xport[6] as u64) << 8)
        | (xport[7] as u64);

    if mantissa == 0 {
        return Some(if sign != 0 { -0.0_f64 } else { 0.0_f64 });
    }

    // Position of leading 1 bit (0 = LSB), within a 64-bit word where
    // the mantissa occupies bits 55-0.
    let leading_zeros = mantissa.leading_zeros() as i32;
    let k = 63 - leading_zeros; // 0-indexed bit position from LSB

    // value = mantissa × 2^(4×ibm_exp − 312)
    // = 2^k × (1 + frac/2^k) × 2^(4×ibm_exp − 312)
    // → ieee_exp = k + 4×ibm_exp − 312 + 1023 = k + 4×ibm_exp + 711
    let ieee_exp = k + 4 * ibm_exp + 711;

    if ieee_exp <= 0 {
        return Some(if sign != 0 { -0.0_f64 } else { 0.0_f64 });
    }
    if ieee_exp >= 2047 {
        return Some(if sign != 0 {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        });
    }

    // Extract 52-bit IEEE fraction from the bits below the leading 1.
    let frac_bits = mantissa ^ (1u64 << k); // clear leading 1
    let fraction: u64 = if k >= 52 {
        frac_bits >> (k - 52)
    } else {
        frac_bits << (52 - k)
    };
    let fraction = fraction & 0x000F_FFFF_FFFF_FFFF;

    let bits: u64 = (sign << 63) | ((ieee_exp as u64) << 52) | fraction;
    Some(f64::from_bits(bits))
}

// Decode a numeric XPORT field of `width` bytes into an f64.
// The field is zero-padded on the right to 8 bytes before conversion.
fn decode_xpt_numeric(field: &[u8]) -> Option<f64> {
    let mut padded = [0u8; 8];
    let n = field.len().min(8);
    padded[..n].copy_from_slice(&field[..n]);
    xpt_to_f64(&padded)
}

// ────────────────────────────────────────────────────────────────
// Data
// ────────────────────────────────────────────────────────────────

/// The rows `opts` asks for. Transport files have no value labels, and only
/// SAS can tell their special missing values apart: all read as null.
pub(crate) fn batches(source: Arc<dyn ReadSource>, opts: &ScanOptions) -> ReadResult<Batches> {
    let meta = read_xpt_metadata(source.as_ref())?;
    let names: Vec<&str> = meta.columns.iter().map(|c| c.name.as_str()).collect();
    let columns = select_columns(&names, opts)?
        .into_iter()
        .map(|i| output_column(i, &meta.columns[i], opts))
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
/// the data ends: it's padded with spaces to whole records, so rows of spaces
/// at the end are taken for padding, unless they are too long for that.
fn count_rows(source: &dyn ReadSource, meta: &XptMetadata) -> ReadResult<usize> {
    const BLOCK_BYTES: usize = 64 << 10;
    let row_len = meta.row_length;
    let data_len = source
        .byte_len()
        .map_err(|e| ReadError::Message(format!("XPT stat: {e}")))?
        .saturating_sub(meta.data_offset);
    let Some(mut rows) = (data_len as usize).checked_div(row_len) else {
        return Ok(0);
    };
    if let Some(recorded) = meta.row_count {
        if recorded > rows {
            return Err(ReadError::Message(format!(
                "SAS transport file: expected {recorded} rows (as its header records), found \
                 {rows}; the file may be truncated or damaged"
            )));
        }
        return Ok(recorded);
    }
    if row_len >= LINE_LEN {
        return Ok(rows);
    }
    let mut reader = source.open_reader()?;
    let mut block = Vec::new();
    while rows > 0 {
        let start = rows - (BLOCK_BYTES / row_len).clamp(1, rows);
        block.resize((rows - start) * row_len, 0);
        reader.seek(SeekFrom::Start(
            meta.data_offset + start as u64 * row_len as u64,
        ))?;
        reader.read_exact(&mut block)?;
        if let Some(last) = block.iter().rposition(|&b| b != b' ') {
            return Ok(start + last / row_len + 1);
        }
        rows = start;
    }
    Ok(0)
}

/// Column `i` of the file.
fn output_column(i: usize, column: &XptColumn, opts: &ScanOptions) -> OutputColumn {
    let name = column.name.as_str();
    let field = column.row_offset..column.row_offset + column.storage_width;
    if column.col_type == XptColumnType::Character {
        let null_if_empty = opts.missing_string_as_null;
        let diagnostics = opts.diagnostics.clone();
        let tally_name = column.name.clone();
        return OutputColumn::text(name, field, move || {
            let encoding = encoding_rs::UTF_8;
            let tally = InvalidTextTally::new(diagnostics.as_ref(), i, &tally_name, encoding);
            let mut text = TextDecoder::new(encoding, tally);
            move |cell, out| match text.decode(trim_trailing_pad(cell)) {
                "" if null_if_empty => out.append_null(),
                value => out.append_value(value),
            }
        });
    }
    let read = decode_xpt_numeric;
    match TimeKind::of_format(&column.format) {
        Some(TimeKind::Date) => {
            OutputColumn::values::<Date32Type>(name, field, move |b| read(b).map(sas_date_to_days))
        }
        Some(TimeKind::DateTime) => {
            OutputColumn::values::<TimestampMicrosecondType>(name, field, move |b| {
                read(b).map(sas_datetime_to_micros)
            })
        }
        Some(TimeKind::Time) => {
            OutputColumn::values::<Time64NanosecondType>(name, field, move |b| {
                read(b).map(sas_time_to_nanos)
            })
        }
        None => OutputColumn::values::<Float64Type>(name, field, read),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::test_utils;
    use crate::source::{InMemorySource, LocalFileSource};
    use std::path::Path;

    #[test]
    fn projected_columns_match_full_read() {
        // Upstream's test data is not vendored; use the R package's fixture (gitignored).
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/testthat/fixtures/sas/xpt/sample.xpt");
        if !path.exists() {
            return;
        }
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
            version: 5,
            table_name: String::new(),
            file_label: String::new(),
            columns: Vec::new(),
            table: Vec::new(),
            row_length,
            row_count,
            data_offset: 0,
        };
        count_rows(&InMemorySource::new(data.to_vec()), &meta)
    }

    #[test]
    fn a_first_byte_alone_is_a_missing_value() {
        for first in [b'.', b'_', b'A', b'Z', 0x6D, 0x80] {
            assert_eq!(xpt_to_f64(&[first, 0, 0, 0, 0, 0, 0, 0]), None);
            assert_eq!(decode_xpt_numeric(&[first, 0, 0]), None);
        }
        assert_eq!(xpt_to_f64(&[0; 8]), Some(0.0));
        assert_eq!(xpt_to_f64(&[0x41, 0x10, 0, 0, 0, 0, 0, 0]), Some(1.0));
    }

    #[test]
    fn rows_of_spaces_at_the_end_are_padding() {
        assert_eq!(count(b"abcd    efgh          "), 3);
        assert_eq!(count(&[b"abcd", &[b' '; 200_000][..]].concat()), 1);
        assert_eq!(count(&[b' '; 80]), 0);
        assert_eq!(count(b""), 0);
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
        let number = |bytes: [u8; 8]| xpt_to_f64(&bytes);
        assert_eq!(number([0x41, 0x10, 0, 0, 0, 0, 0, 0]), Some(1.0));
        assert_eq!(number([0xC1, 0x10, 0, 0, 0, 0, 0, 0]), Some(-1.0));
        assert_eq!(number([0x42, 0x64, 0, 0, 0, 0, 0, 0]), Some(100.0));
        assert_eq!(number([0; 8]), Some(0.0));
    }

    #[test]
    fn the_largest_numbers_stand_for_infinity() {
        let mut bytes = [0xFF; 8];
        assert_eq!(xpt_to_f64(&bytes), Some(f64::NEG_INFINITY));
        bytes[0] = 0x7F;
        assert_eq!(xpt_to_f64(&bytes), Some(f64::INFINITY));
        bytes[7] = 0xFE;
        assert!(xpt_to_f64(&bytes).is_some_and(f64::is_finite));
    }
}
