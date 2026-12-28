use crate::source::read_bytes;
use crate::stata::encoding;
use crate::stata::error::{Error, Result};
use crate::stata::types::{
    Endian, Header, Metadata, NumericType, ValueLabel, ValueLabelKey, VarType, Variable,
};
use crate::stata::value::{missing_rules, offset_to_stata_label, read_i32_tagged, MissingRules};
use crate::variables::VariableMetadata;
use byteorder::{BigEndian, LittleEndian, ReadBytesExt};
use std::io::{Read, Seek, SeekFrom};

/// `encoding` overrides the text encoding, which formats before 118 don't
/// record (see [`encoding::default_encoding`]).
pub fn read_metadata<R: Read + Seek>(
    reader: &mut R,
    header: &Header,
    encoding: Option<&'static encoding_rs::Encoding>,
) -> Result<Metadata> {
    let layout = layout_for_version(header.version)?;

    let mut metadata = Metadata {
        row_count: header.nobs,
        byte_order: header.endian,
        encoding: encoding.unwrap_or_else(|| encoding::default_encoding(header.version)),
        ..Metadata::default()
    };

    read_label_and_timestamp(reader, header.endian, &layout, &mut metadata)?;

    if layout.file_is_xmlish {
        read_tag(reader, b"</header>")?;
        let (data_offset, strls_offset, value_labels_offset) = read_map(reader, header.endian)?;
        metadata.data_offset = Some(data_offset);
        metadata.strls_offset = Some(strls_offset);
        metadata.value_labels_offset = Some(value_labels_offset);
    }

    let typlist = read_typlist(reader, header.endian, header.nvars as usize, &layout)?;
    let varnames = read_string_table(
        reader,
        header.nvars as usize,
        layout.variable_name_len,
        layout.file_is_xmlish,
        b"<varnames>",
        b"</varnames>",
        metadata.encoding,
    )?;
    let sort_order = read_sortlist(
        reader,
        header.endian,
        header.nvars as usize,
        layout.file_is_xmlish,
        layout.srtlist_entry_len,
    )?;
    let formats = read_string_table(
        reader,
        header.nvars as usize,
        layout.fmtlist_entry_len,
        layout.file_is_xmlish,
        b"<formats>",
        b"</formats>",
        metadata.encoding,
    )?;
    let value_label_names = read_string_table(
        reader,
        header.nvars as usize,
        layout.lbllist_entry_len,
        layout.file_is_xmlish,
        b"<value_label_names>",
        b"</value_label_names>",
        metadata.encoding,
    )?;
    let variable_labels = read_string_table(
        reader,
        header.nvars as usize,
        layout.variable_labels_entry_len,
        layout.file_is_xmlish,
        b"<variable_labels>",
        b"</variable_labels>",
        metadata.encoding,
    )?;

    metadata.sort_order = sort_order;

    let n = header.nvars as usize;
    let mut variables = Vec::with_capacity(n);
    let mut storage_widths = Vec::with_capacity(n);
    let mut table = Vec::with_capacity(n);

    for (i, &typecode) in typlist.iter().enumerate() {
        let (var_type, storage_width) = typecode_to_vartype(typecode, &layout)?;
        storage_widths.push(storage_width);
        let name = varnames.get(i).cloned().unwrap_or_default();
        let format = formats.get(i).cloned().filter(|s| !s.is_empty());
        let label = variable_labels.get(i).cloned().filter(|s| !s.is_empty());
        let value_label_name = value_label_names.get(i).cloned().filter(|s| !s.is_empty());
        table.push(VariableMetadata {
            name: name.clone(),
            label,
            format: format.clone(),
            is_string: !matches!(var_type, VarType::Numeric(_)),
            ..VariableMetadata::default()
        });
        variables.push(Variable {
            name,
            var_type,
            format,
            value_label_name,
        });
    }

    metadata.variables = variables;
    metadata.storage_widths = storage_widths;
    if !layout.file_is_xmlish {
        let data_offset = skip_expansion_fields(reader, header.endian, &layout)? as u64;
        metadata.data_offset = Some(data_offset);
    }

    if metadata.value_labels_offset.is_none() {
        if let Some(data_offset) = metadata.data_offset {
            let record_len: u64 = metadata.storage_widths.iter().map(|v| *v as u64).sum();
            let data_bytes = record_len
                .checked_mul(metadata.row_count)
                .ok_or_else(|| Error::ParseError("data size overflow".to_string()))?;
            metadata.value_labels_offset = Some(data_offset.saturating_add(data_bytes));
        }
    }

    let value_labels = read_value_labels(reader, header, &layout, &metadata)?;

    for (variable, var) in table.iter_mut().zip(&metadata.variables) {
        let set = var
            .value_label_name
            .as_ref()
            .and_then(|name| value_labels.iter().find(|set| &set.name == name));
        if let Some(set) = set {
            variable.value_labels = label_pairs(set, missing_rules(header.version));
        }
    }

    metadata.table = table;
    metadata.value_labels = value_labels;

    Ok(metadata)
}

/// The codes and labels of `set`, in file order. Its mapping holds each
/// integer twice (as `Integer` and `Double`): the first is kept.
fn label_pairs(set: &ValueLabel, rules: MissingRules) -> Vec<(String, String)> {
    let mut seen = std::collections::HashSet::new();
    set.mapping
        .iter()
        .map(|(key, label)| {
            let code = match key {
                ValueLabelKey::Integer(v) => value_label_code(*v, rules),
                // Stata label keys are integers; the double copy must give
                // the same text.
                ValueLabelKey::Double(v) if v.fract() == 0.0 && v.abs() <= f64::from(i32::MAX) => {
                    value_label_code(*v as i32, rules)
                }
                ValueLabelKey::Double(v) => v.to_string(),
                ValueLabelKey::Str(s) => s.clone(),
            };
            (code, label.clone())
        })
        .filter(|(code, _)| seen.insert(code.clone()))
        .collect()
}

#[derive(Debug, Clone)]
struct Layout {
    file_is_xmlish: bool,
    typlist_version: u16,
    typlist_entry_len: usize,
    variable_name_len: usize,
    fmtlist_entry_len: usize,
    lbllist_entry_len: usize,
    variable_labels_entry_len: usize,
    data_label_len: usize,
    data_label_len_len: usize,
    timestamp_len: usize,
    srtlist_entry_len: usize,
    expansion_len_len: usize,
    value_label_table_len_len: usize,
    value_label_table_labname_len: usize,
    value_label_table_padding_len: usize,
}

fn layout_for_version(ds_format: u16) -> Result<Layout> {
    if !(102..=119).contains(&ds_format) {
        return Err(Error::UnsupportedFormat(format!(
            "unsupported Stata version: {ds_format}"
        )));
    }

    let fmtlist_entry_len = if ds_format < 105 {
        7
    } else if ds_format < 114 {
        12
    } else if ds_format < 118 {
        49
    } else {
        57
    };

    let typlist_version = if ds_format >= 117 {
        117
    } else if ds_format >= 111 {
        111
    } else {
        0
    };

    let (data_label_len_len, timestamp_len) = if ds_format >= 118 {
        (2, 18)
    } else if ds_format >= 117 {
        (1, 18)
    } else {
        (0, if ds_format < 105 { 0 } else { 18 })
    };

    let (lbllist_entry_len, variable_name_len) = if ds_format < 110 {
        (9, 9)
    } else if ds_format < 118 {
        (33, 33)
    } else {
        (129, 129)
    };

    let (variable_labels_entry_len, data_label_len) = if ds_format < 108 {
        (32, 32)
    } else if ds_format < 118 {
        (81, 81)
    } else {
        (321, 321)
    };

    let typlist_entry_len = if ds_format < 117 { 1 } else { 2 };
    let srtlist_entry_len = if ds_format < 119 { 2 } else { 4 };
    let expansion_len_len = if ds_format < 105 {
        0
    } else if ds_format < 110 {
        2
    } else {
        4
    };
    // Up to format 105 (Stata 5) a table starts with its number of entries
    // (2 bytes), after with its length in bytes (4). The name is as long as a
    // variable name.
    let (value_label_table_len_len, value_label_table_padding_len) =
        if ds_format <= 105 { (2, 1) } else { (4, 3) };
    let value_label_table_labname_len = variable_name_len;

    Ok(Layout {
        file_is_xmlish: ds_format >= 117,
        typlist_version,
        typlist_entry_len,
        variable_name_len,
        fmtlist_entry_len,
        lbllist_entry_len,
        variable_labels_entry_len,
        data_label_len,
        data_label_len_len,
        timestamp_len,
        srtlist_entry_len,
        expansion_len_len,
        value_label_table_len_len,
        value_label_table_labname_len,
        value_label_table_padding_len,
    })
}

fn read_label_and_timestamp<R: Read>(
    reader: &mut R,
    endian: Endian,
    layout: &Layout,
    metadata: &mut Metadata,
) -> Result<()> {
    let label_len = if layout.file_is_xmlish {
        read_tag(reader, b"<label>")?;
        if layout.data_label_len_len == 2 {
            read_u16_endian(reader, endian)? as usize
        } else if layout.data_label_len_len == 1 {
            reader.read_u8()? as usize
        } else {
            layout.data_label_len
        }
    } else {
        layout.data_label_len
    };

    if label_len > 0 {
        let mut buf = vec![0u8; label_len];
        reader.read_exact(&mut buf)?;
        let label = read_string(&buf, metadata.encoding);
        if !label.is_empty() {
            metadata.data_label = Some(label);
        }
    }

    if layout.file_is_xmlish {
        read_tag(reader, b"</label>")?;
        read_tag(reader, b"<timestamp>")?;
    }

    let ts_len = if layout.file_is_xmlish {
        reader.read_u8()? as usize
    } else {
        layout.timestamp_len
    };

    if ts_len > 0 {
        let mut buf = vec![0u8; ts_len];
        reader.read_exact(&mut buf)?;
        let ts = read_string(&buf, metadata.encoding);
        if !ts.is_empty() {
            metadata.timestamp = Some(ts);
        }
    }

    if layout.file_is_xmlish {
        read_tag(reader, b"</timestamp>")?;
    }

    Ok(())
}

fn read_map<R: Read>(reader: &mut R, endian: Endian) -> Result<(u64, u64, u64)> {
    read_tag(reader, b"<map>")?;
    let mut map = [0u64; 14];
    for entry in &mut map {
        *entry = read_u64_endian(reader, endian)?;
    }
    read_tag(reader, b"</map>")?;
    Ok((map[9], map[10], map[11]))
}

fn read_typlist<R: Read>(
    reader: &mut R,
    endian: Endian,
    nvar: usize,
    layout: &Layout,
) -> Result<Vec<u16>> {
    let buf = read_chunk(
        reader,
        layout.file_is_xmlish,
        b"<variable_types>",
        nvar * layout.typlist_entry_len,
        b"</variable_types>",
    )?;
    let mut typlist = vec![0u16; nvar];
    if layout.typlist_entry_len == 1 {
        for (t, &b) in typlist.iter_mut().zip(&buf) {
            *t = u16::from(b);
        }
    } else {
        let mut cursor = std::io::Cursor::new(&buf);
        for t in &mut typlist {
            *t = read_u16_endian(&mut cursor, endian)?;
        }
    }
    Ok(typlist)
}

fn read_string_table<R: Read>(
    reader: &mut R,
    nvar: usize,
    entry_len: usize,
    xmlish: bool,
    start_tag: &[u8],
    end_tag: &[u8],
    encoding: &'static encoding_rs::Encoding,
) -> Result<Vec<String>> {
    let buf = read_chunk(reader, xmlish, start_tag, nvar * entry_len, end_tag)?;
    let mut out = Vec::with_capacity(nvar);
    for i in 0..nvar {
        let start = i * entry_len;
        let end = start + entry_len;
        out.push(read_string(&buf[start..end], encoding));
    }
    Ok(out)
}

fn read_sortlist<R: Read>(
    reader: &mut R,
    endian: Endian,
    nvar: usize,
    xmlish: bool,
    entry_len: usize,
) -> Result<Vec<u32>> {
    let count = nvar + 1;
    let size = count * entry_len;
    let buf = read_chunk(reader, xmlish, b"<sortlist>", size, b"</sortlist>")?;

    let mut out = Vec::with_capacity(count);
    let mut cursor = std::io::Cursor::new(&buf);
    if entry_len == 2 {
        for _ in 0..count {
            out.push(read_u16_endian(&mut cursor, endian)? as u32);
        }
    } else if entry_len == 4 {
        for _ in 0..count {
            out.push(read_u32_endian(&mut cursor, endian)?);
        }
    } else {
        return Err(Error::ParseError(format!(
            "invalid sortlist entry length: {entry_len}"
        )));
    }
    Ok(out)
}

fn typecode_to_vartype(typecode: u16, layout: &Layout) -> Result<(VarType, u16)> {
    match layout.typlist_version {
        111 => match typecode {
            0xFB => Ok((VarType::Numeric(NumericType::Byte), 1)),
            0xFC => Ok((VarType::Numeric(NumericType::Int), 2)),
            0xFD => Ok((VarType::Numeric(NumericType::Long), 4)),
            0xFE => Ok((VarType::Numeric(NumericType::Float), 4)),
            0xFF => Ok((VarType::Numeric(NumericType::Double), 8)),
            _ => Ok((VarType::Str(typecode), typecode)),
        },
        117 => match typecode {
            0xFFFA => Ok((VarType::Numeric(NumericType::Byte), 1)),
            0xFFF9 => Ok((VarType::Numeric(NumericType::Int), 2)),
            0xFFF8 => Ok((VarType::Numeric(NumericType::Long), 4)),
            0xFFF7 => Ok((VarType::Numeric(NumericType::Float), 4)),
            0xFFF6 => Ok((VarType::Numeric(NumericType::Double), 8)),
            0x8000 => Ok((VarType::StrL, 8)),
            _ => Ok((VarType::Str(typecode), typecode)),
        },
        _ => {
            if typecode < 0x7F {
                let var = match typecode as u8 {
                    b'b' => VarType::Numeric(NumericType::Byte),
                    b'i' => VarType::Numeric(NumericType::Int),
                    b'l' => VarType::Numeric(NumericType::Long),
                    b'f' => VarType::Numeric(NumericType::Float),
                    b'd' => VarType::Numeric(NumericType::Double),
                    _ => return Err(Error::InvalidTypeCode(typecode)),
                };
                let width = match var {
                    VarType::Numeric(NumericType::Byte) => 1,
                    VarType::Numeric(NumericType::Int) => 2,
                    VarType::Numeric(NumericType::Long) => 4,
                    VarType::Numeric(NumericType::Float) => 4,
                    VarType::Numeric(NumericType::Double) => 8,
                    _ => 0,
                };
                Ok((var, width))
            } else {
                let len = typecode - 0x7F;
                Ok((VarType::Str(len), len))
            }
        }
    }
}

fn read_string(bytes: &[u8], encoding: &'static encoding_rs::Encoding) -> String {
    let len = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    encoding::decode_string(&bytes[..len], encoding)
}

/// The `len` bytes between the tags `start` and `end`.
fn read_chunk<R: Read>(
    reader: &mut R,
    xmlish: bool,
    start: &[u8],
    len: usize,
    end: &[u8],
) -> Result<Vec<u8>> {
    if xmlish {
        read_tag(reader, start)?;
    }
    let bytes = read_bytes(reader, len)?;
    if xmlish {
        read_tag(reader, end)?;
    }
    Ok(bytes)
}

fn read_tag<R: Read>(reader: &mut R, tag: &[u8]) -> Result<()> {
    let mut buf = vec![0u8; tag.len()];
    reader.read_exact(&mut buf)?;
    if buf != tag {
        return Err(Error::ParseError(format!(
            "expected tag {:?}, got {:?}",
            String::from_utf8_lossy(tag),
            String::from_utf8_lossy(&buf)
        )));
    }
    Ok(())
}

fn read_u16_endian<R: Read>(reader: &mut R, endian: Endian) -> Result<u16> {
    Ok(match endian {
        Endian::Little => reader.read_u16::<LittleEndian>()?,
        Endian::Big => reader.read_u16::<BigEndian>()?,
    })
}

fn read_u32_endian<R: Read>(reader: &mut R, endian: Endian) -> Result<u32> {
    Ok(match endian {
        Endian::Little => reader.read_u32::<LittleEndian>()?,
        Endian::Big => reader.read_u32::<BigEndian>()?,
    })
}

fn read_u64_endian<R: Read>(reader: &mut R, endian: Endian) -> Result<u64> {
    Ok(match endian {
        Endian::Little => reader.read_u64::<LittleEndian>()?,
        Endian::Big => reader.read_u64::<BigEndian>()?,
    })
}

fn read_value_labels<R: Read + Seek>(
    reader: &mut R,
    header: &Header,
    layout: &Layout,
    metadata: &Metadata,
) -> Result<Vec<ValueLabel>> {
    let Some(offset) = metadata.value_labels_offset else {
        return Ok(Vec::new());
    };

    reader.seek(SeekFrom::Start(offset))?;
    if layout.file_is_xmlish {
        read_tag(reader, b"<value_labels>")?;
    }
    let position = reader.stream_position()?;

    // What a file without tags has after its data is its value labels.
    let end = reader.seek(SeekFrom::End(0))?;
    reader.seek(SeekFrom::Start(position))?;
    let mut sets = Vec::new();
    while if layout.file_is_xmlish {
        starts_value_label_set(reader)?
    } else {
        reader.stream_position()? < end
    } {
        sets.push(read_value_label_set(
            reader,
            header.endian,
            layout,
            metadata.encoding,
        )?);
    }
    Ok(sets)
}

/// Read the tag before a set of value labels, or, if there is none, the one
/// after all of them.
fn starts_value_label_set<R: Read>(reader: &mut R) -> Result<bool> {
    let mut tag = [0; 5];
    reader.read_exact(&mut tag)?;
    match &tag {
        b"<lbl>" => Ok(true),
        b"</val" => read_tag(reader, b"ue_labels>").map(|()| false),
        _ => Err(Error::ParseError("invalid value labels tag".to_string())),
    }
}

fn read_value_label_set<R: Read + Seek>(
    reader: &mut R,
    endian: Endian,
    layout: &Layout,
    encoding: &'static encoding_rs::Encoding,
) -> Result<ValueLabel> {
    // Old tables hold `len` 2-byte values, then as many 8-byte labels.
    let old_style = layout.value_label_table_len_len == 2;
    let len = if old_style {
        read_u16_endian(reader, endian)? as usize * 10
    } else {
        read_u32_endian(reader, endian)? as usize
    };
    let name = read_bytes(reader, layout.value_label_table_labname_len)?;
    let name = read_string(&name, encoding);
    reader.seek(SeekFrom::Current(
        layout.value_label_table_padding_len as i64,
    ))?;
    let table = read_bytes(reader, len)?;
    if layout.file_is_xmlish {
        read_tag(reader, b"</lbl>")?;
    }

    let labels = if old_style {
        old_value_labels(&table, endian, encoding)
    } else {
        value_labels(&table, endian, encoding)
            .ok_or_else(|| Error::ParseError(format!("the value labels {name} are damaged")))?
    };
    let mapping = labels
        .into_iter()
        .flat_map(|(value, label)| {
            [
                (ValueLabelKey::Integer(value), label.clone()),
                (ValueLabelKey::Double(f64::from(value)), label),
            ]
        })
        .collect();
    Ok(ValueLabel {
        name,
        mapping: std::sync::Arc::new(mapping),
    })
}

/// The values and labels of a table of a format before 106.
fn old_value_labels(
    table: &[u8],
    endian: Endian,
    encoding: &'static encoding_rs::Encoding,
) -> Vec<(i32, String)> {
    let (values, texts) = table.split_at(table.len() / 10 * 2);
    let values = values.as_chunks::<2>().0.iter().map(|&value| match endian {
        Endian::Little => i16::from_le_bytes(value),
        Endian::Big => i16::from_be_bytes(value),
    });
    let texts = texts.as_chunks::<8>().0;
    let texts = texts.iter().map(|text| read_string(text, encoding));
    values.map(i32::from).zip(texts).collect()
}

/// The values and labels of a table: their number `n` and the length of their
/// text, where each of `n` labels starts in it, `n` values, and the text.
/// `None` if they don't fit in it.
fn value_labels(
    table: &[u8],
    endian: Endian,
    encoding: &'static encoding_rs::Encoding,
) -> Option<Vec<(i32, String)>> {
    if table.is_empty() {
        return Some(Vec::new());
    }
    let int = |bytes: &[u8; 4]| match endian {
        Endian::Little => i32::from_le_bytes(*bytes),
        Endian::Big => i32::from_be_bytes(*bytes),
    };
    let length = |bytes: &[u8; 4]| usize::try_from(int(bytes)).ok();

    let (n, table) = table.split_first_chunk::<4>()?;
    let (text_len, table) = table.split_first_chunk::<4>()?;
    let numbers_len = length(n)?.checked_mul(4)?;
    let (starts, table) = table.split_at_checked(numbers_len)?;
    let (values, table) = table.split_at_checked(numbers_len)?;
    let text = table.get(..length(text_len)?)?;

    let starts = starts.as_chunks::<4>().0.iter();
    let values = values.as_chunks::<4>().0.iter();
    starts
        .zip(values)
        .map(|(start, value)| {
            let label = text.get(length(start)?..).filter(|text| !text.is_empty())?;
            Some((int(value), read_string(label, encoding)))
        })
        .collect()
}

fn skip_expansion_fields<R: Read + Seek>(
    reader: &mut R,
    endian: Endian,
    layout: &Layout,
) -> Result<u64> {
    if layout.expansion_len_len == 0 {
        return Ok(reader.stream_position()?);
    }

    loop {
        let mut data_type = [0u8; 1];
        reader.read_exact(&mut data_type)?;

        let len = if layout.expansion_len_len == 2 {
            read_u16_endian(reader, endian)? as usize
        } else {
            read_u32_endian(reader, endian)? as usize
        };

        if data_type[0] == 0 && len == 0 {
            break;
        }

        if data_type[0] != 1 || len > (1 << 20) {
            return Err(Error::ParseError("invalid expansion field".to_string()));
        }

        reader.seek(SeekFrom::Current(len as i64))?;
    }

    Ok(reader.stream_position()?)
}

/// A value-label key as text: the number, or Stata's missing-value notation
/// (`.`, `.a` to `.z`) if the data's integers of that value are missing.
fn value_label_code(v: i32, rules: MissingRules) -> String {
    match read_i32_tagged(&v.to_le_bytes(), Endian::Little, rules) {
        (Some(v), _) => v.to_string(),
        (None, code) => offset_to_stata_label(code.unwrap_or(0)),
    }
}

#[cfg(test)]
mod value_label_code_tests {
    use super::value_label_code;
    use crate::stata::value::missing_rules;

    fn code(v: i32, version: u16) -> String {
        value_label_code(v, missing_rules(version))
    }

    #[test]
    fn missing_value_codes_use_stata_notation() {
        assert_eq!(code(-3, 113), "-3");
        assert_eq!(code(2_147_483_620, 113), "2147483620");
        assert_eq!(code(2_147_483_621, 113), ".");
        assert_eq!(code(2_147_483_622, 113), ".a");
        assert_eq!(code(2_147_483_647, 113), ".z");
    }

    #[test]
    fn only_the_largest_code_is_missing_before_format_113() {
        assert_eq!(code(2_147_483_621, 111), "2147483621");
        assert_eq!(code(2_147_483_646, 111), "2147483646");
        assert_eq!(code(2_147_483_647, 111), ".");
    }
}
