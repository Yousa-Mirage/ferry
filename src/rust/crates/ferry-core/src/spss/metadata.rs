use crate::source::{capacity, read_bytes};
use crate::spss::error::{Error, Result};
use crate::spss::types::{
    ColumnPlan, Endian, Header, Metadata, ValueLabelKey, ValueLabels, VarType,
};
use crate::text_utils::{decode_field, trim_trailing_pad};
use crate::variables::{Code, VariableMetadata};
use std::io::{Read, Seek, SeekFrom};

/// Discard `n` bytes by reading them into a stack buffer.
/// Uses `read_exact` which is zero-syscall for a buffered reader,
/// unlike `seek(SeekFrom::Current(n))` which calls `stream_position()` for every seek.
#[inline]
fn drain<R: Read>(reader: &mut R, n: usize) -> std::io::Result<()> {
    let mut buf = [0u8; 512];
    let mut remaining = n;
    while remaining > 0 {
        let chunk = remaining.min(buf.len());
        reader.read_exact(&mut buf[..chunk])?;
        remaining -= chunk;
    }
    Ok(())
}

const REC_TYPE_VARIABLE: u32 = 2;
const REC_TYPE_VALUE_LABEL: u32 = 3;
const REC_TYPE_VALUE_LABEL_VARIABLES: u32 = 4;
const REC_TYPE_DOCUMENT: u32 = 6;
const REC_TYPE_HAS_DATA: u32 = 7;
const REC_TYPE_DICT_TERMINATION: u32 = 999;

const SUBTYPE_CHAR_ENCODING: u32 = 20;
const SUBTYPE_INTEGER_INFO: u32 = 3;
const SUBTYPE_VAR_DISPLAY: u32 = 11;
const SUBTYPE_LONG_VAR_NAME: u32 = 13;
const SUBTYPE_VERY_LONG_STR: u32 = 14;
const SUBTYPE_LONG_STRING_VALUE_LABELS: u32 = 21;
const SUBTYPE_LONG_STRING_MISSING_VALUES: u32 = 22;

/// Pre-scan the record stream to find the character encoding, then reset to the start.
/// This ensures variable labels are decoded with the correct encoding from the outset.
fn prescan_char_encoding<R: Read + Seek>(
    reader: &mut R,
    header: &Header,
) -> Option<&'static encoding_rs::Encoding> {
    let start = reader.stream_position().ok()?;
    let result = prescan_char_encoding_inner(reader, header);
    reader.seek(SeekFrom::Start(start)).ok()?;
    result
}

fn prescan_char_encoding_inner<R: Read + Seek>(
    reader: &mut R,
    header: &Header,
) -> Option<&'static encoding_rs::Encoding> {
    let mut fallback_encoding: Option<&'static encoding_rs::Encoding> = None;
    loop {
        let rec_type = read_u32(reader, header.endian).ok()?;
        match rec_type {
            REC_TYPE_VARIABLE => {
                let mut buf = [0u8; 28];
                reader.read_exact(&mut buf).ok()?;
                let has_label = read_i32(&buf[4..8], header.endian);
                let n_missing = read_i32(&buf[8..12], header.endian);
                if has_label != 0 {
                    let len = read_u32(reader, header.endian).ok()? as usize;
                    let padded = len.div_ceil(4) * 4;
                    drain(reader, padded).ok()?;
                }
                let abs_missing = n_missing.unsigned_abs() as usize;
                if abs_missing > 0 {
                    drain(reader, abs_missing * 8).ok()?;
                }
            }
            REC_TYPE_VALUE_LABEL => {
                let count = read_u32(reader, header.endian).ok()? as usize;
                for _ in 0..count {
                    drain(reader, 8).ok()?;
                    let vlen = read_u8(reader).ok()? as usize;
                    let padded = ((vlen + 8) / 8) * 8 - 1;
                    drain(reader, padded).ok()?;
                }
                let _rec = read_u32(reader, header.endian).ok()?;
                let var_count = read_u32(reader, header.endian).ok()? as usize;
                drain(reader, var_count * 4).ok()?;
            }
            REC_TYPE_VALUE_LABEL_VARIABLES => {
                let var_count = read_u32(reader, header.endian).ok()? as usize;
                drain(reader, var_count * 4).ok()?;
            }
            REC_TYPE_DOCUMENT => {
                let line_count = read_u32(reader, header.endian).ok()? as usize;
                drain(reader, line_count * 80).ok()?;
            }
            REC_TYPE_HAS_DATA => {
                let subtype = read_u32(reader, header.endian).ok()?;
                let size = read_u32(reader, header.endian).ok()? as usize;
                let count = read_u32(reader, header.endian).ok()? as usize;
                let data_len = size * count;
                if subtype == SUBTYPE_CHAR_ENCODING && data_len > 0 {
                    let buf = read_bytes(reader, data_len).ok()?;
                    if let Ok(codepage) = std::str::from_utf8(&buf)
                        && let Some(enc) =
                            encoding_rs::Encoding::for_label(codepage.trim().as_bytes())
                    {
                        return Some(enc);
                    }
                } else if subtype == SUBTYPE_INTEGER_INFO && data_len >= 8 * 4 {
                    let buf = read_bytes(reader, data_len).ok()?;
                    let character_code = read_i32_from(&buf, 28, header.endian).ok()?;
                    if character_code > 0
                        && let Some(enc) = encoding_for_code(character_code)
                    {
                        fallback_encoding = Some(enc);
                    }
                } else {
                    drain(reader, data_len).ok()?;
                }
            }
            _ => break,
        }
    }
    fallback_encoding
}

fn read_u8<R: Read>(reader: &mut R) -> Result<u8> {
    let mut buf = [0u8; 1];
    reader.read_exact(&mut buf)?;
    Ok(buf[0])
}

pub fn read_metadata<R: Read + Seek>(reader: &mut R, header: &Header) -> Result<Metadata> {
    let encoding = prescan_char_encoding(reader, header).unwrap_or(encoding_rs::WINDOWS_1252);

    let mut variables: Vec<ColumnPlan> =
        Vec::with_capacity(capacity(header.nominal_case_size.max(0) as usize));
    // What the file says about each variable, in step with `variables`.
    let mut table: Vec<VariableMetadata> =
        Vec::with_capacity(capacity(header.nominal_case_size.max(0) as usize));

    let row_count = header.row_count.max(0) as u64;
    let data_offset: Option<u64>;
    let mut value_labels: Vec<ValueLabels> = Vec::new();

    // Very-long-string continuation records (found via subtype 14). Older writers gave
    // these names that can collide with real short names, so name lookups must skip them.
    let mut ghosts: Vec<bool> = Vec::new();
    // Subtype 13 (long names) is applied after subtype 14 so ghosts are known first.
    let mut pending_long_names: Option<Vec<u8>> = None;
    let mut current_offset = 0usize;
    let mut offset_to_idx: std::collections::HashMap<usize, usize> =
        std::collections::HashMap::new();

    loop {
        let rec_type = read_u32(reader, header.endian)?;
        if rec_type != REC_TYPE_VARIABLE {
            add_missing_continuations(variables.last_mut(), &mut current_offset);
        }
        match rec_type {
            REC_TYPE_VARIABLE => {
                if let Some(plan) = read_variable_record(
                    reader,
                    header,
                    encoding,
                    &mut variables,
                    &mut table,
                    &mut current_offset,
                )? {
                    offset_to_idx.insert(plan.offset, variables.len());
                    variables.push(plan);
                }
            }
            REC_TYPE_VALUE_LABEL => {
                read_value_label_record(
                    reader,
                    header,
                    encoding,
                    &mut variables,
                    &mut value_labels,
                    &offset_to_idx,
                )?;
            }
            REC_TYPE_VALUE_LABEL_VARIABLES => {
                let var_count = read_u32(reader, header.endian)? as usize;
                drain(reader, var_count * 4)?;
            }
            REC_TYPE_DOCUMENT => {
                let line_count = read_u32(reader, header.endian)? as usize;
                drain(reader, line_count * 80)?;
            }
            REC_TYPE_HAS_DATA => {
                let subtype = read_u32(reader, header.endian)?;
                let size = read_u32(reader, header.endian)? as usize;
                let count = read_u32(reader, header.endian)? as usize;
                let data_len = size * count;
                if subtype == SUBTYPE_VAR_DISPLAY && data_len > 0 {
                    let buf = read_bytes(reader, data_len)?;
                    parse_variable_display_parameters(
                        &buf,
                        header,
                        count,
                        &mut variables,
                        &mut table,
                    )?;
                } else if subtype == SUBTYPE_VERY_LONG_STR && data_len > 0 {
                    let buf = read_bytes(reader, data_len)?;
                    parse_very_long_string_record(&buf, encoding, &mut variables, &mut ghosts)?;
                    flush_long_names(
                        &mut pending_long_names,
                        encoding,
                        &mut variables,
                        &mut table,
                        &ghosts,
                    )?;
                } else if subtype == SUBTYPE_LONG_VAR_NAME && data_len > 0 {
                    let buf = read_bytes(reader, data_len)?;
                    pending_long_names = Some(buf);
                } else if subtype == SUBTYPE_LONG_STRING_VALUE_LABELS && data_len > 0 {
                    flush_long_names(
                        &mut pending_long_names,
                        encoding,
                        &mut variables,
                        &mut table,
                        &ghosts,
                    )?;
                    let buf = read_bytes(reader, data_len)?;
                    parse_long_string_value_labels(
                        &buf,
                        header,
                        encoding,
                        &mut variables,
                        &mut value_labels,
                    )?;
                } else if subtype == SUBTYPE_LONG_STRING_MISSING_VALUES && data_len > 0 {
                    flush_long_names(
                        &mut pending_long_names,
                        encoding,
                        &mut variables,
                        &mut table,
                        &ghosts,
                    )?;
                    let buf = read_bytes(reader, data_len)?;
                    parse_long_string_missing_values(
                        &buf,
                        header,
                        encoding,
                        &mut variables,
                        &mut table,
                    )?;
                } else {
                    drain(reader, data_len)?;
                }
            }
            REC_TYPE_DICT_TERMINATION => {
                flush_long_names(
                    &mut pending_long_names,
                    encoding,
                    &mut variables,
                    &mut table,
                    &ghosts,
                )?;
                let _filler = read_u32(reader, header.endian)?;
                data_offset = Some(reader.stream_position()?);
                break;
            }
            _ => {
                return Err(Error::Parse(format!(
                    "unknown SPSS record type {}",
                    rec_type
                )));
            }
        }
    }

    // Coalesce very-long-string continuation segments.
    coalesce_very_long_strings(&mut variables, &mut table)?;

    Ok(Metadata {
        variables,
        table,
        file_label: decode_text(&header.file_label, encoding),
        row_count,
        data_offset,
        encoding,
        value_labels,
        diagnostics: None,
    })
}

fn coalesce_very_long_strings(
    variables: &mut Vec<ColumnPlan>,
    table: &mut Vec<VariableMetadata>,
) -> Result<()> {
    let mut i = 0usize;
    while i < variables.len() {
        let string_len = variables[i].string_len;
        let is_long = variables[i].var_type == VarType::Str && string_len > 255;
        if !is_long {
            i += 1;
            continue;
        }

        let n_segments = string_len.div_ceil(252);
        if n_segments <= 1 {
            i += 1;
            continue;
        }

        // Every segment is a string of 255 bytes, but the last has what is left: 252 of
        // each before it count. Another variable among them is one that isn't theirs.
        let end = i + n_segments;
        let last_len = string_len - (n_segments - 1) * 252;
        let is_segment = |(n, v): (usize, &ColumnPlan)| {
            let len = if n + 1 < n_segments { 255 } else { last_len };
            v.var_type == VarType::Str && v.width == len.div_ceil(8)
        };
        let segments = variables.get(i..end).unwrap_or_default();
        if segments.is_empty() || !segments.iter().enumerate().all(is_segment) {
            return Err(Error::Parse(format!(
                "the variables after {} aren't the rest of a string of {string_len} bytes",
                variables[i].name
            )));
        }

        let total_width: usize = variables[i..end].iter().map(|v| v.width).sum();
        variables[i].width = total_width;
        variables.drain(i + 1..end);
        table.drain(i + 1..end);
        // The segments' formats say 255; the string is longer.
        table[i].format = Some(format!("A{string_len}"));
        i += 1;
    }
    Ok(())
}

/// Counts the segments of `last`, the last variable read, that have no
/// continuation record. Some writers, like IBM SPSS Modeler, leave out these
/// records of strings longer than 8 bytes, but not the segments in the data.
fn add_missing_continuations(last: Option<&mut ColumnPlan>, current_offset: &mut usize) {
    if let Some(variable) = last {
        // Only strings have a length.
        let segments = variable.string_len.div_ceil(8);
        if variable.width == 1 && segments > 1 {
            variable.width = segments;
            *current_offset += segments - 1;
        }
    }
}

/// Reads a variable, adding what the file says about it to `table`. `None` if
/// the record is a string continuation.
fn read_variable_record<R: Read + Seek>(
    reader: &mut R,
    header: &Header,
    encoding: &'static encoding_rs::Encoding,
    variables: &mut [ColumnPlan],
    table: &mut Vec<VariableMetadata>,
    current_offset: &mut usize,
) -> Result<Option<ColumnPlan>> {
    let mut buf = [0u8; 28];
    reader.read_exact(&mut buf)?;

    let typ = read_i32(&buf[0..4], header.endian);
    let has_label = read_i32(&buf[4..8], header.endian);
    let n_missing = read_i32(&buf[8..12], header.endian);
    if !(-3..=3).contains(&n_missing) {
        return Err(Error::Parse(format!(
            "invalid number of missing values: {n_missing}"
        )));
    }
    let print_format = read_i32(&buf[12..16], header.endian);
    let name = decode_name(&buf[20..28], encoding);

    if typ < 0 {
        let variable = variables
            .last_mut()
            .filter(|v| v.var_type == VarType::Str)
            .ok_or_else(|| Error::Parse("string continuation without base variable".to_string()))?;
        variable.width += 1;
        *current_offset += 1;
        // Some files repeat the string's label or missing values here.
        if has_label != 0 {
            let len = read_u32(reader, header.endian)? as usize;
            drain(reader, len.div_ceil(4) * 4)?;
        }
        drain(reader, n_missing.unsigned_abs() as usize * 8)?;
        return Ok(None);
    }
    add_missing_continuations(variables.last_mut(), current_offset);

    // Longer strings are stored as several variables.
    if typ > 255 {
        return Err(Error::Parse(format!("string variable of {typ} bytes")));
    }
    let var_type = if typ == 0 {
        VarType::Numeric
    } else {
        VarType::Str
    };
    let string_len = if typ > 0 { typ as usize } else { 0 };
    let width = 1;
    let offset = *current_offset;
    *current_offset += width;

    let (format_type, format_width, format_decimals) = decode_format(print_format);
    let time_kind = super::time_kind_of_format(format_type.into());

    let mut label: Option<String> = None;
    if has_label != 0 {
        let len = read_u32(reader, header.endian)? as usize;
        let padded = len.div_ceil(4) * 4;
        let label_buf = read_bytes(reader, padded)?;
        let raw = &label_buf[..len.min(label_buf.len())];
        label = Some(decode_text(raw, encoding));
    }

    let mut missing_doubles = Vec::new();
    let mut missing_strings = Vec::new();
    for _ in 0..n_missing.unsigned_abs() {
        let mut raw = [0u8; 8];
        reader.read_exact(&mut raw)?;
        if var_type == VarType::Numeric {
            missing_doubles.push(read_f64(&raw, header.endian));
        } else {
            let s = decode_text(&raw, encoding);
            missing_strings.push(s);
        }
    }
    let mut missing_range = None;
    if n_missing < 0 {
        // The first two values are a range, with maybe a single one after it.
        let single = missing_doubles.split_off(missing_doubles.len().min(2));
        if let [a, b] = missing_doubles[..] {
            missing_range = Some((a.min(b), a.max(b)));
        }
        missing_doubles = single;
    }

    let numbers = missing_doubles.iter().copied().map(Code::Number);
    let texts = missing_strings.iter().cloned().map(Code::Text);
    let missing_values = numbers.chain(texts).collect();
    table.push(VariableMetadata {
        name: name.clone(),
        label,
        format: super::format_string(
            format_type.into(),
            format_width.into(),
            format_decimals.into(),
        ),
        is_string: string_len > 0,
        missing_values,
        missing_range: missing_range.map(|(low, high)| (open_end(low), open_end(high))),
        ..Default::default()
    });

    Ok(Some(ColumnPlan {
        name: name.clone(),
        short_name: name,
        var_type,
        width,
        string_len,
        time_kind,
        value_labels: None,
        offset,
        missing_range,
        missing_doubles,
        missing_strings,
    }))
}

fn decode_format(format: i32) -> (u8, u8, u8) {
    let format = format as u32;
    (
        ((format >> 16) & 0xff) as u8,
        ((format >> 8) & 0xff) as u8,
        (format & 0xff) as u8,
    )
}

fn parse_variable_display_parameters(
    data: &[u8],
    header: &Header,
    count: usize,
    variables: &mut [ColumnPlan],
    table: &mut [VariableMetadata],
) -> Result<()> {
    if count == 0 || data.len() < count * 4 {
        return Ok(());
    }

    let var_count = variables.len();
    if var_count == 0 {
        return Ok(());
    }

    let total_segments: usize = variables.iter().map(|v| v.width.max(1)).sum();
    let (params_per_var, segment_based) = if count == var_count * 3 {
        (3, false)
    } else if count == var_count * 2 {
        (2, false)
    } else if count == total_segments * 3 {
        (3, true)
    } else if count == total_segments * 2 {
        (2, true)
    } else {
        return Ok(());
    };

    let mut values = Vec::with_capacity(capacity(count));
    for i in 0..count {
        values.push(read_i32_from(data, i * 4, header.endian)?);
    }

    let mut pos = 0usize;
    for (var, about) in variables.iter().zip(table) {
        if pos + params_per_var > values.len() {
            break;
        }
        about.measure = measure_str_from_i32(values[pos]);
        if params_per_var == 3 {
            about.display_width = Some(values[pos + 1]);
            about.alignment = alignment_str_from_i32(values[pos + 2]);
        } else {
            about.alignment = alignment_str_from_i32(values[pos + 1]);
        }
        pos += params_per_var * if segment_based { var.width.max(1) } else { 1 };
    }

    Ok(())
}

fn measure_str_from_i32(value: i32) -> Option<&'static str> {
    match value {
        0 => Some("Unknown"),
        1 => Some("Nominal"),
        2 => Some("Ordinal"),
        3 => Some("Scale"),
        _ => None,
    }
}

fn alignment_str_from_i32(value: i32) -> Option<&'static str> {
    match value {
        0 => Some("Left"),
        1 => Some("Right"),
        2 => Some("Center"),
        _ => None,
    }
}

fn read_value_label_record<R: Read + Seek>(
    reader: &mut R,
    header: &Header,
    encoding: &'static encoding_rs::Encoding,
    variables: &mut [ColumnPlan],
    value_labels: &mut Vec<ValueLabels>,
    offset_to_idx: &std::collections::HashMap<usize, usize>,
) -> Result<()> {
    let entry_count = read_u32(reader, header.endian)? as usize;
    let mut raw_values = Vec::with_capacity(capacity(entry_count));
    let mut labels = Vec::with_capacity(capacity(entry_count));

    for _ in 0..entry_count {
        let mut raw = [0u8; 8];
        reader.read_exact(&mut raw)?;
        let mut len_buf = [0u8; 1];
        reader.read_exact(&mut len_buf)?;
        let unpadded = len_buf[0] as usize;
        let label_buf = &mut [0u8; 255][..((unpadded + 8) / 8) * 8 - 1];
        reader.read_exact(label_buf)?;
        let label = decode_text(label_buf, encoding);
        raw_values.push(raw);
        labels.push(label);
    }

    let rec_type = read_u32(reader, header.endian)?;
    if rec_type != REC_TYPE_VALUE_LABEL_VARIABLES {
        return Err(Error::Parse(
            "invalid value label variables record".to_string(),
        ));
    }
    let var_count = read_u32(reader, header.endian)? as usize;
    let mut var_offsets = Vec::with_capacity(capacity(var_count));
    for _ in 0..var_count {
        let off = read_u32(reader, header.endian)?;
        var_offsets.push(off);
    }

    let mut is_string = false;
    for off in &var_offsets {
        let target = off.saturating_sub(1) as usize;
        if let Some(&idx) = offset_to_idx.get(&target)
            && variables[idx].var_type == VarType::Str
        {
            is_string = true;
            break;
        }
    }

    let key = |raw: [u8; 8]| match is_string {
        true => ValueLabelKey::Str(decode_text(&raw, encoding)),
        false => ValueLabelKey::Double(read_f64(&raw, header.endian)),
    };
    for off in var_offsets {
        let target = off.saturating_sub(1) as usize;
        if let Some(&idx) = offset_to_idx.get(&target) {
            variables[idx].value_labels = Some(value_labels.len());
        }
    }
    value_labels.push(raw_values.into_iter().map(key).zip(labels).collect());
    Ok(())
}

fn parse_very_long_string_record(
    data: &[u8],
    encoding: &'static encoding_rs::Encoding,
    variables: &mut [ColumnPlan],
    ghosts: &mut Vec<bool>,
) -> Result<()> {
    ghosts.resize(variables.len(), false);
    // Entries are in dictionary order, so match each one at or after the previous match.
    // This keeps continuation records whose names collide with real variables from
    // being mistaken for them.
    let mut cursor = 0usize;
    let mut pos = 0usize;
    while pos < data.len() {
        let end = data[pos..]
            .iter()
            .position(|&b| b == b'\t')
            .map(|i| pos + i)
            .unwrap_or(data.len());
        let entry: Vec<u8> = data[pos..end].iter().copied().filter(|b| *b != 0).collect();
        pos = if end < data.len() { end + 1 } else { end };
        if entry.is_empty() {
            continue;
        }
        let Some(eq) = entry.iter().position(|&b| b == b'=') else {
            continue;
        };
        let key = decode_field(&entry[..eq], encoding).to_ascii_lowercase();
        let val = decode_field(&entry[eq + 1..], encoding).trim().to_string();
        let Ok(len) = val.parse::<usize>() else {
            continue;
        };
        let matches = |i: usize| {
            !ghosts[i]
                && (variables[i].short_name.eq_ignore_ascii_case(&key)
                    || variables[i].name.eq_ignore_ascii_case(&key))
        };
        let found = (cursor..variables.len())
            .find(|&i| matches(i))
            .or_else(|| (0..cursor).find(|&i| matches(i)));
        if let Some(idx) = found {
            variables[idx].string_len = len;
            let n_segments = len.div_ceil(252);
            if len > 255 && n_segments > 1 {
                let last = (idx + n_segments).min(variables.len());
                for g in ghosts[idx + 1..last].iter_mut() {
                    *g = true;
                }
                cursor = last;
            } else {
                cursor = idx + 1;
            }
        }
    }
    Ok(())
}

fn flush_long_names(
    pending: &mut Option<Vec<u8>>,
    encoding: &'static encoding_rs::Encoding,
    variables: &mut [ColumnPlan],
    table: &mut [VariableMetadata],
    ghosts: &[bool],
) -> Result<()> {
    if let Some(buf) = pending.take() {
        parse_long_variable_names_record(&buf, encoding, variables, table, ghosts)?;
    }
    Ok(())
}

fn parse_long_variable_names_record(
    data: &[u8],
    encoding: &'static encoding_rs::Encoding,
    variables: &mut [ColumnPlan],
    table: &mut [VariableMetadata],
    ghosts: &[bool],
) -> Result<()> {
    let mut name_to_idx: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for (i, v) in variables.iter().enumerate() {
        if !ghosts.get(i).copied().unwrap_or(false) {
            name_to_idx.entry(v.name.to_ascii_lowercase()).or_insert(i);
        }
    }
    let mut pos = 0usize;
    while pos < data.len() {
        let end = data[pos..]
            .iter()
            .position(|&b| b == b'\t')
            .map(|i| pos + i)
            .unwrap_or(data.len());
        let entry: Vec<u8> = data[pos..end].iter().copied().filter(|b| *b != 0).collect();
        pos = if end < data.len() { end + 1 } else { end };
        if entry.is_empty() {
            continue;
        }
        if let Some(eq) = entry.iter().position(|&b| b == b'=') {
            let key = decode_field(&entry[..eq], encoding)
                .trim()
                .to_ascii_lowercase();
            let val = decode_field(&entry[eq + 1..], encoding).trim().to_string();
            if key.is_empty() || val.is_empty() {
                continue;
            }
            if let Some(&idx) = name_to_idx.get(&key) {
                variables[idx].name = val.clone();
                table[idx].name = val;
            }
        }
    }
    Ok(())
}

fn parse_long_string_value_labels(
    data: &[u8],
    header: &Header,
    encoding: &'static encoding_rs::Encoding,
    variables: &mut [ColumnPlan],
    value_labels: &mut Vec<ValueLabels>,
) -> Result<()> {
    let mut key_to_idx: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (i, v) in variables.iter().enumerate() {
        key_to_idx.entry(v.name.to_ascii_lowercase()).or_insert(i);
        key_to_idx
            .entry(v.short_name.to_ascii_lowercase())
            .or_insert(i);
    }
    let mut pos = 0usize;
    while pos < data.len() {
        let (var_name, next) = read_pascal_string(data, pos, header.endian, encoding)?;
        pos = next;
        if pos >= data.len() {
            break;
        }
        if pos + 8 > data.len() {
            return Err(Error::Parse(
                "invalid long string value label header".to_string(),
            ));
        }
        let string_len = read_u32_from(data, pos, header.endian)? as usize;
        pos += 4;
        let label_count = read_u32_from(data, pos, header.endian)? as usize;
        pos += 4;
        let mut labels = Vec::with_capacity(capacity(label_count));
        for _ in 0..label_count {
            let value_len = read_u32_from(data, pos, header.endian)? as usize;
            pos += 4;
            if pos + value_len > data.len() {
                return Err(Error::Parse(
                    "invalid long string value label value".to_string(),
                ));
            }
            let value = decode_text(&data[pos..pos + value_len], encoding);
            pos += value_len;
            let label_len = read_u32_from(data, pos, header.endian)? as usize;
            pos += 4;
            if pos + label_len > data.len() {
                return Err(Error::Parse("invalid long string value label".to_string()));
            }
            let label = decode_text(&data[pos..pos + label_len], encoding);
            pos += label_len;
            labels.push((ValueLabelKey::Str(value), label));
        }
        if let Some(&idx) = key_to_idx.get(&var_name.to_ascii_lowercase()) {
            if string_len > 0 && variables[idx].string_len < string_len {
                variables[idx].string_len = string_len;
            }
            variables[idx].value_labels = Some(value_labels.len());
        }
        value_labels.push(labels);
    }
    Ok(())
}

fn parse_long_string_missing_values(
    data: &[u8],
    header: &Header,
    encoding: &'static encoding_rs::Encoding,
    variables: &mut [ColumnPlan],
    table: &mut [VariableMetadata],
) -> Result<()> {
    let name_to_idx: std::collections::HashMap<String, usize> = variables
        .iter()
        .enumerate()
        .map(|(i, v)| (v.name.clone(), i))
        .collect();
    let mut pos = 0usize;
    while pos < data.len() {
        let (name, next) = read_pascal_string(data, pos, header.endian, encoding)?;
        pos = next;
        if pos >= data.len() {
            return Err(Error::Parse(
                "unexpected end in long string missing values".to_string(),
            ));
        }
        let n_missing = data[pos] as usize;
        pos += 1;
        if n_missing == 0 || n_missing > 3 {
            return Err(Error::Parse(
                "invalid long string missing count".to_string(),
            ));
        }
        if pos + 4 > data.len() {
            return Err(Error::Parse(
                "invalid long string missing value length".to_string(),
            ));
        }
        let len = read_u32_from(data, pos, header.endian)? as usize;
        pos += 4;
        let mut values = Vec::with_capacity(capacity(n_missing));
        for _ in 0..n_missing {
            // Old versions of PSPP repeat the length, always 8, before each
            // value; no value starts with these bytes.
            if len == 8 && read_u32_from(data, pos, header.endian).is_ok_and(|l| l == 8) {
                pos += 4;
            }
            if pos + len > data.len() {
                return Err(Error::Parse(
                    "invalid long string missing value".to_string(),
                ));
            }
            let s = decode_text(&data[pos..pos + len], encoding);
            values.push(s);
            pos += len;
        }
        let idx = name_to_idx.get(name.as_str()).copied();
        if let Some(idx) = idx.filter(|&i| table[i].is_string) {
            table[idx].missing_values = values.iter().cloned().map(Code::Text).collect();
            variables[idx].missing_strings = values;
        }
    }
    Ok(())
}

fn read_u32<R: Read>(reader: &mut R, endian: Endian) -> Result<u32> {
    let mut buf = [0u8; 4];
    reader.read_exact(&mut buf)?;
    Ok(match endian {
        Endian::Little => u32::from_le_bytes(buf),
        Endian::Big => u32::from_be_bytes(buf),
    })
}

fn read_i32(buf: &[u8], endian: Endian) -> i32 {
    let mut bytes = [0u8; 4];
    bytes.copy_from_slice(buf);
    match endian {
        Endian::Little => i32::from_le_bytes(bytes),
        Endian::Big => i32::from_be_bytes(bytes),
    }
}

fn read_i32_from(data: &[u8], offset: usize, endian: Endian) -> Result<i32> {
    if offset + 4 > data.len() {
        return Err(Error::Parse("read_i32_from out of bounds".to_string()));
    }
    Ok(read_i32(&data[offset..offset + 4], endian))
}

fn read_u32_from(data: &[u8], offset: usize, endian: Endian) -> Result<u32> {
    if offset + 4 > data.len() {
        return Err(Error::Parse("read_u32_from out of bounds".to_string()));
    }
    let mut bytes = [0u8; 4];
    bytes.copy_from_slice(&data[offset..offset + 4]);
    Ok(match endian {
        Endian::Little => u32::from_le_bytes(bytes),
        Endian::Big => u32::from_be_bytes(bytes),
    })
}

fn read_f64(buf: &[u8], endian: Endian) -> f64 {
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(buf);
    match endian {
        Endian::Little => f64::from_le_bytes(bytes),
        Endian::Big => f64::from_be_bytes(bytes),
    }
}

/// A name, without the spaces around it.
fn decode_name(buf: &[u8], encoding: &'static encoding_rs::Encoding) -> String {
    decode_text(buf, encoding).trim().to_string()
}

/// A label, or a string value, without the padding after it: the spaces before
/// it are part of it, as in the data.
fn decode_text(buf: &[u8], encoding: &'static encoding_rs::Encoding) -> String {
    decode_field(trim_trailing_pad(buf), encoding)
}

fn encoding_for_code(code: i32) -> Option<&'static encoding_rs::Encoding> {
    let label = match code {
        2 | 3 | 1252 => "windows-1252",
        65001 => "utf-8",
        1200 => "utf-16le",
        1201 => "utf-16be",
        65000 => "utf-7",
        437 => "cp437",
        850 => "cp850",
        852 => "cp852",
        855 => "cp855",
        857 => "cp857",
        858 => "cp858",
        860 => "cp860",
        861 => "cp861",
        862 => "cp862",
        863 => "cp863",
        864 => "cp864",
        865 => "cp865",
        866 => "cp866",
        869 => "cp869",
        874 => "cp874",
        932 => "shift_jis",
        936 => "gbk",
        949 => "euc-kr",
        950 => "big5",
        1250 => "windows-1250",
        1251 => "windows-1251",
        1253 => "windows-1253",
        1254 => "windows-1254",
        1255 => "windows-1255",
        1256 => "windows-1256",
        1257 => "windows-1257",
        1258 => "windows-1258",
        28591 => "iso-8859-1",
        28592 => "iso-8859-2",
        28593 => "iso-8859-3",
        28594 => "iso-8859-4",
        28595 => "iso-8859-5",
        28596 => "iso-8859-6",
        28597 => "iso-8859-7",
        28598 => "iso-8859-8",
        28599 => "iso-8859-9",
        28605 => "iso-8859-15",
        20866 => "koi8-r",
        21866 => "koi8-u",
        51932 => "euc-jp",
        51936 => "gbk",
        51949 => "euc-kr",
        54936 => "gb18030",
        _ => return None,
    };
    encoding_rs::Encoding::for_label(label.as_bytes())
}

fn read_pascal_string(
    data: &[u8],
    pos: usize,
    endian: Endian,
    encoding: &'static encoding_rs::Encoding,
) -> Result<(String, usize)> {
    if pos + 4 > data.len() {
        return Err(Error::Parse("invalid pascal string".to_string()));
    }
    let len = read_u32_from(data, pos, endian)? as usize;
    let start = pos + 4;
    let end = start + len;
    if end > data.len() {
        return Err(Error::Parse("invalid pascal string length".to_string()));
    }
    let s = decode_field(&data[start..end], encoding);
    Ok((s, end))
}

/// SPSS writes the open ends of `LO THRU x` and `x THRU HI` as its lowest and
/// highest doubles; report them as infinities, like the .por reader and
/// ReadStat.
fn open_end(v: f64) -> f64 {
    // SPSS's LOWEST is the double just above -DBL_MAX (which is SYSMIS).
    const LOWEST: f64 = -1.797_693_134_862_315_5e308;
    if v <= LOWEST {
        f64::NEG_INFINITY
    } else if v >= f64::MAX {
        f64::INFINITY
    } else {
        v
    }
}

#[cfg(test)]
mod open_end_tests {
    use super::open_end;

    #[test]
    fn lowest_and_highest_become_infinite() {
        assert_eq!(open_end(-1.797_693_134_862_315_5e308), f64::NEG_INFINITY);
        assert_eq!(open_end(f64::MAX), f64::INFINITY);
        assert_eq!(open_end(-5.0), -5.0);
        assert_eq!(open_end(1e300), 1e300);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, ErrorKind};

    fn header() -> Header {
        Header {
            endian: Endian::Little,
            compression: 0,
            nominal_case_size: 2,
            row_count: 0,
            bias: 100.0,
            file_label: Vec::new(),
        }
    }

    fn integers(values: &[i32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// The record of a variable of type `typ`: a number (0), a string of that
    /// many bytes, or what continues one (-1). `rest` is its label and its
    /// missing values, if it has them.
    fn variable(typ: i32, name: &[u8; 8], has_label: i32, n_missing: i32, rest: &[u8]) -> Vec<u8> {
        let fields = integers(&[2, typ, has_label, n_missing, 0, 0]);
        [&fields[..], name, rest].concat()
    }

    fn number(name: &[u8; 8]) -> Vec<u8> {
        variable(0, name, 0, 0, &[])
    }

    fn string(len: i32, name: &[u8; 8]) -> Vec<u8> {
        variable(len, name, 0, 0, &[])
    }

    /// A string of `len` bytes, up to 255, with the records that continue it.
    fn continued_string(len: i32, name: &[u8; 8]) -> Vec<u8> {
        let continuations = string(-1, b"        ").repeat((len as usize - 1) / 8);
        [string(len, name), continuations].concat()
    }

    /// A label of a variable, padded with `x`s, which aren't part of it.
    fn label(text: &[u8]) -> Vec<u8> {
        let mut label = [&integers(&[text.len() as i32]), text].concat();
        label.resize(label.len().next_multiple_of(4), b'x');
        label
    }

    /// Labels of values, all shorter than 8 bytes, and the positions in a row,
    /// from 1, of the variables that have them.
    fn value_labels(labels: &[([u8; 8], &[u8])], positions: &[i32]) -> Vec<u8> {
        let mut record = integers(&[3, labels.len() as i32]);
        for (value, label) in labels {
            record.extend(value);
            record.push(label.len() as u8);
            record.extend(*label);
            record.resize(record.len() + 7 - label.len(), b' ');
        }
        record.extend(integers(&[4, positions.len() as i32]));
        record.extend(integers(positions));
        record
    }

    fn extension(subtype: i32, data: &[u8]) -> Vec<u8> {
        [&integers(&[7, subtype, 1, data.len() as i32]), data].concat()
    }

    /// Record 7/3 of a file in `code_page`.
    fn integer_info(code_page: i32) -> Vec<u8> {
        extension(3, &integers(&[0, 0, 0, 0, 0, 0, 0, code_page]))
    }

    fn end() -> Vec<u8> {
        integers(&[999, 0])
    }

    /// The metadata of a file whose dictionary is `records`.
    fn read(records: &[Vec<u8>]) -> Result<Metadata> {
        read_metadata(&mut Cursor::new(records.concat()), &header())
    }

    fn read_whole(records: &[Vec<u8>]) -> Metadata {
        let records = [&records.concat()[..], &end()].concat();
        let metadata = read(std::slice::from_ref(&records)).unwrap();
        assert_eq!(metadata.data_offset, Some(records.len() as u64));
        metadata
    }

    /// Where the variables are in a row, and how many segments they have.
    fn offsets(records: &[Vec<u8>]) -> Vec<(usize, usize)> {
        let variables = read_whole(records).variables;
        variables.iter().map(|v| (v.offset, v.width)).collect()
    }

    #[test]
    fn strings_have_the_segments_of_their_continuation_records() {
        let records = [
            continued_string(20, b"TEXT    "),
            number(b"NUMBER  "),
            string(8, b"SHORT   "),
            number(b"LAST    "),
        ];
        assert_eq!(offsets(&records), [(0, 3), (3, 1), (4, 1), (5, 1)]);
    }

    #[test]
    fn strings_without_continuation_records_take_their_segments() {
        let records = [
            string(20, b"TEXT    "),
            number(b"NUMBER  "),
            string(8, b"SHORT   "),
            string(12, b"LAST    "),
        ];
        assert_eq!(offsets(&records), [(0, 3), (3, 1), (4, 1), (5, 2)]);
    }

    #[test]
    fn continuation_records_can_have_labels_and_missing_values() {
        let rest = [&label(b"label")[..], &[0; 8]].concat();
        let records = [
            string(12, b"TEXT    "),
            variable(-1, b"        ", 1, 1, &rest),
            number(b"NUMBER  "),
        ];
        assert_eq!(offsets(&records), [(0, 2), (2, 1)]);
    }

    #[test]
    fn labels_of_variables_end_before_their_padding() {
        for text in ["", "a", "abcd", "abcde", " abc"] {
            let record = variable(0, b"NUMBER  ", 1, 0, &label(text.as_bytes()));
            let metadata = read_whole(&[record, number(b"NEXT    ")]);
            assert_eq!(metadata.table[0].label.as_deref(), Some(text));
            assert_eq!(metadata.table[1].name, "NEXT");
        }
    }

    #[test]
    fn a_negative_number_of_missing_values_stands_for_a_range() {
        let read = |n_missing: i32, values: &[f64]| {
            let values: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
            let record = variable(0, b"NUMBER  ", 0, n_missing, &values);
            let variable = read_whole(&[record]).variables.remove(0);
            (variable.missing_range, variable.missing_doubles)
        };
        assert_eq!(read(3, &[1.0, 3.0, 9.0]), (None, vec![1.0, 3.0, 9.0]));
        assert_eq!(read(-2, &[1.0, 3.0]), (Some((1.0, 3.0)), vec![]));
        assert_eq!(read(-3, &[3.0, 1.0, 9.0]), (Some((1.0, 3.0)), vec![9.0]));
        // Not something that SPSS writes.
        assert_eq!(read(-1, &[1.0]), (None, vec![]));
    }

    #[test]
    fn value_labels_are_those_of_the_variables_at_their_positions() {
        let one = 1f64.to_le_bytes();
        let metadata = read_whole(&[
            continued_string(12, b"TEXT    "),
            number(b"FIRST   "),
            number(b"SECOND  "),
            number(b"THIRD   "),
            value_labels(&[(one, b"one")], &[3, 5]),
            value_labels(&[(*b"a       ", b"letter"), (*b"b       ", b"")], &[1]),
        ]);
        let labels: Vec<_> = metadata.described_variables();
        let labels: Vec<_> = labels.into_iter().map(|v| v.value_labels).collect();
        let numbers = vec![(Code::Number(1.0), "one".to_string())];
        let text = |value: &str, label: &str| (Code::Text(value.to_string()), label.to_string());
        let texts = vec![text("a", "letter"), text("b", "")];
        assert_eq!(labels, [texts, numbers.clone(), vec![], numbers]);
    }

    #[test]
    fn records_without_a_use_are_skipped() {
        let document = [&integers(&[6, 2])[..], &[b'd'; 160]].concat();
        let metadata = read_whole(&[
            number(b"NUMBER  "),
            document,
            integers(&[4, 1, 1]),
            extension(99, b"unknown"),
            extension(13, b""),
            extension(13, b"NUMBER=a_longer_name"),
        ]);
        assert_eq!(metadata.variables[0].name, "a_longer_name");
        assert_eq!(metadata.table[0].name, "a_longer_name");
    }

    #[test]
    fn long_names_are_not_those_of_the_segments_of_long_strings() {
        // The second segment of the long string has the name of a variable.
        let metadata = read_whole(&[
            continued_string(255, b"TEXT    "),
            continued_string(48, b"NUMBER  "),
            number(b"NUMBER  "),
            extension(13, b"TEXT=long_text\tNUMBER=long_number"),
            extension(14, b"TEXT=00300\0\t"),
        ]);
        let names: Vec<_> = metadata.variables.iter().map(|v| &v.name).collect();
        assert_eq!(names, ["long_text", "long_number"]);
        assert_eq!(metadata.variables[0].string_len, 300);
        assert_eq!(metadata.variables[1].offset, 32 + 6);
    }

    /// The label "\u{e9}" in several encodings, whose records come after it.
    #[test]
    fn labels_have_the_encoding_that_later_records_name() {
        let read = |label_bytes: &[u8], records: &[Vec<u8>]| {
            let record = variable(0, b"NUMBER  ", 1, 0, &label(label_bytes));
            let metadata = read_whole(&[&[record], records].concat());
            metadata.table[0].label.clone().unwrap()
        };
        let named = |name: &[u8]| extension(20, name);
        assert_eq!(read(b"\xe9", &[]), "\u{e9}");
        assert_eq!(
            read(b"\xc3\xa9", &[integer_info(1252), named(b"UTF-8")]),
            "\u{e9}"
        );
        assert_eq!(
            read(b"\xc3\xa9", &[named(b"UTF-8"), integer_info(1252)]),
            "\u{e9}"
        );
        assert_eq!(read(b"\xc3\xa9", &[integer_info(65001)]), "\u{e9}");
        // The first name counts, and the last code page, if they are known.
        assert_eq!(
            read(b"\xc3\xa9", &[named(b"utf-8 "), named(b"GBK")]),
            "\u{e9}"
        );
        assert_eq!(read(b"\xc3\xa9", &[named(b"?"), named(b"UTF-8")]), "\u{e9}");
        assert_eq!(
            read(b"\xc3\xa9", &[integer_info(65001), named(b"?")]),
            "\u{e9}"
        );
        assert_eq!(
            read(b"\xc3\xa9", &[integer_info(936), integer_info(65001)]),
            "\u{e9}"
        );
        assert_eq!(
            read(b"\xc3\xa9", &[integer_info(65001), integer_info(-1)]),
            "\u{e9}"
        );
    }

    /// The missing values read from a record 7/22 of variable `V`, whose
    /// data after its name and their number is `values`.
    fn long_string_missing_values(n: u8, values: &[&[u8]]) -> Vec<String> {
        let data = [b"\x01\0\0\0V", &[n][..], &values.concat()].concat();
        let metadata = read_whole(&[string(12, b"V       "), extension(22, &data)]);
        let strings = metadata.variables[0].missing_strings.clone();
        let codes: Vec<Code> = strings.iter().cloned().map(Code::Text).collect();
        assert_eq!(metadata.table[0].missing_values, codes);
        strings
    }

    #[test]
    fn missing_values_of_long_strings_have_one_length() {
        let values: [&[u8]; 3] = [b"\x08\0\0\0", b"MISSING ", b"MISSING2"];
        assert_eq!(
            long_string_missing_values(2, &values),
            ["MISSING", "MISSING2"]
        );
    }

    #[test]
    fn missing_values_of_long_strings_can_repeat_their_length() {
        let values: [&[u8]; 4] = [b"\x08\0\0\0", b"MISSING ", b"\x08\0\0\0", b"MISSING2"];
        assert_eq!(
            long_string_missing_values(2, &values),
            ["MISSING", "MISSING2"]
        );
    }

    #[test]
    fn a_dictionary_cut_off_anywhere_ended_too_early() {
        let labelled = [&label(b"label")[..], &[0; 8]].concat();
        let records = [
            variable(0, b"NUMBER  ", 1, 1, &labelled),
            string(12, b"TEXT    "),
            variable(-1, b"        ", 1, 1, &labelled),
            value_labels(&[(1f64.to_le_bytes(), b"one")], &[1]),
            integers(&[4, 1, 1]),
            [&integers(&[6, 1])[..], &[b'd'; 80]].concat(),
            integer_info(65001),
            extension(13, b"NUMBER=a_longer_name"),
            extension(99, b"unknown"),
            end(),
        ]
        .concat();
        assert!(read(std::slice::from_ref(&records)).is_ok());
        for len in 0..records.len() {
            let error = read(&[records[..len].to_vec()]).unwrap_err();
            let Error::Io(error) = error else {
                panic!("cut off after {len} bytes: {error}");
            };
            assert_eq!(error.kind(), ErrorKind::UnexpectedEof, "{len}");
        }
    }

    #[test]
    fn damaged_records_are_errors() {
        let error = |records: &[Vec<u8>]| read(records).unwrap_err().to_string();
        let continuation = || string(-1, b"        ");
        for (records, expected) in [
            // What follows them is missing too, but they come first.
            (
                vec![variable(0, b"NUMBER  ", 1, 4, &[])],
                "number of missing values: 4",
            ),
            (
                vec![variable(256, b"TEXT    ", 1, 0, &[])],
                "string variable of 256 bytes",
            ),
            (vec![continuation()], "continuation without base variable"),
            (
                vec![number(b"NUMBER  "), continuation()],
                "continuation without base variable",
            ),
            (
                vec![integers(&[3, 0, 7])],
                "invalid value label variables record",
            ),
            (vec![integers(&[5])], "unknown SPSS record type 5"),
        ] {
            let error = error(&records);
            assert!(error.contains(expected), "{error}");
        }
    }
}
