use crate::output::{select_columns, Batches, NumberLabels, ReadResult};
use crate::source::ReadSource;
use crate::spss::base30;
use crate::spss::error::{Error, Result};
use crate::spss::types::FormatClass;
use crate::spss::{
    spss_date_to_days, spss_datetime_to_millis, spss_duration_to_micros, spss_time_to_nanos,
};
use crate::variables::VariableMetadata;
use crate::ScanOptions;
use arrow_array::builder::{
    Date32Builder, DurationMicrosecondBuilder, Float64Builder, StringViewBuilder,
    Time64NanosecondBuilder, TimestampMillisecondBuilder,
};
use arrow_array::{ArrayRef, RecordBatch};
use arrow_schema::{Field, Schema};
use std::collections::HashMap;
use std::io::{BufReader, Read};
use std::sync::Arc;

// ─── Constants ────────────────────────────────────────────────────────────────

const POR_LINE_LEN: usize = 80;

// ─── SPSS POR character table ─────────────────────────────────────────────────
//
// Index i → the ASCII byte that SPSS POR "position i" represents.
// Positions 64-73: '0'-'9', 74-99: 'A'-'Z', 100-125: 'a'-'z'.
// All other positions relevant to POR syntax are listed; 0 means no mapping.

static POR_ASCII_LOOKUP: [u8; 256] = {
    let mut t = [0u8; 256];
    // digits
    t[64] = b'0';
    t[65] = b'1';
    t[66] = b'2';
    t[67] = b'3';
    t[68] = b'4';
    t[69] = b'5';
    t[70] = b'6';
    t[71] = b'7';
    t[72] = b'8';
    t[73] = b'9';
    // uppercase
    t[74] = b'A';
    t[75] = b'B';
    t[76] = b'C';
    t[77] = b'D';
    t[78] = b'E';
    t[79] = b'F';
    t[80] = b'G';
    t[81] = b'H';
    t[82] = b'I';
    t[83] = b'J';
    t[84] = b'K';
    t[85] = b'L';
    t[86] = b'M';
    t[87] = b'N';
    t[88] = b'O';
    t[89] = b'P';
    t[90] = b'Q';
    t[91] = b'R';
    t[92] = b'S';
    t[93] = b'T';
    t[94] = b'U';
    t[95] = b'V';
    t[96] = b'W';
    t[97] = b'X';
    t[98] = b'Y';
    t[99] = b'Z';
    // lowercase
    t[100] = b'a';
    t[101] = b'b';
    t[102] = b'c';
    t[103] = b'd';
    t[104] = b'e';
    t[105] = b'f';
    t[106] = b'g';
    t[107] = b'h';
    t[108] = b'i';
    t[109] = b'j';
    t[110] = b'k';
    t[111] = b'l';
    t[112] = b'm';
    t[113] = b'n';
    t[114] = b'o';
    t[115] = b'p';
    t[116] = b'q';
    t[117] = b'r';
    t[118] = b's';
    t[119] = b't';
    t[120] = b'u';
    t[121] = b'v';
    t[122] = b'w';
    t[123] = b'x';
    t[124] = b'y';
    t[125] = b'z';
    // punctuation / special
    t[126] = b' ';
    t[127] = b'.';
    t[128] = b'<';
    t[129] = b'(';
    t[130] = b'+';
    t[131] = b'|';
    t[132] = b'&';
    t[133] = b'[';
    t[134] = b']';
    t[135] = b'!';
    t[136] = b'$';
    t[137] = b'*';
    t[138] = b')';
    t[139] = b';';
    t[140] = b'^';
    t[141] = b'-';
    t[142] = b'/';
    t[143] = b'|';
    t[144] = b',';
    t[145] = b'%';
    t[146] = b'_';
    t[147] = b'>';
    t[148] = b'?';
    t[149] = b'`';
    t[150] = b':';
    t[151] = b'#';
    t[152] = b'@';
    t[153] = b'\'';
    t[154] = b'=';
    t[155] = b'"';
    t[162] = b'~';
    t[184] = b'{';
    t[185] = b'}';
    t[186] = b'\\';
    t
};

// ─── Variable / Metadata ──────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct PorVariable {
    pub name: String,
    pub width: u32,
    pub print_format_type: u32,
    pub print_format_width: u32,
    pub print_format_decimals: u32,
    pub label: Option<String>,
    pub format_class: Option<FormatClass>,
    /// User-defined missing values; read as null.
    pub missing: PorMissing,
    /// Value labels, in file order.
    pub value_labels: Vec<(PorLabelKey, String)>,
}

impl PorVariable {
    fn is_string(&self) -> bool {
        self.width > 0
    }
}

/// User-defined missing values of one variable.
#[derive(Debug, Clone, Default)]
pub struct PorMissing {
    pub values: Vec<f64>,
    /// Inclusive ranges; `LO THRU x` and `x THRU HI` use infinite bounds.
    pub ranges: Vec<(f64, f64)>,
    pub strings: Vec<String>,
}

impl PorMissing {
    fn is_missing_num(&self, v: f64) -> bool {
        self.values.contains(&v) || self.ranges.iter().any(|&(lo, hi)| lo <= v && v <= hi)
    }

    fn is_missing_str(&self, s: &str) -> bool {
        self.strings.iter().any(|m| m == s)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PorLabelKey {
    Double(f64),
    Str(String),
}

#[derive(Debug, Clone)]
pub struct PorMetadata {
    pub file_label: String,
    pub variables: Vec<PorVariable>,
    /// What the file says about each of `variables`.
    pub table: Vec<VariableMetadata>,
}

// ─── Line-aware byte stream ───────────────────────────────────────────────────

struct PorStream<R: Read> {
    inner: R,
    pos: usize,
    pending_spaces: usize,
    space: u8,
    byte2char: [u8; 256],
}

impl<R: Read> PorStream<R> {
    fn new(inner: R) -> Self {
        let mut byte2char = [0u8; 256];
        for i in 0..=255u8 {
            byte2char[i as usize] = i;
        }
        Self {
            inner,
            pos: 0,
            pending_spaces: 0,
            space: b' ',
            byte2char,
        }
    }

    // Read one byte of the logical stream: carriage returns are ignored, and a
    // line feed ends a line, which is padded with spaces to 80 characters if
    // it's shorter, as writers leave out spaces at its end.
    fn read_byte(&mut self) -> Result<u8> {
        loop {
            if self.pending_spaces > 0 {
                self.pending_spaces -= 1;
                return Ok(self.space);
            }
            let mut byte = [0u8; 1];
            if self.inner.read(&mut byte)? == 0 {
                return Err(Error::ParseError("unexpected EOF in POR stream".into()));
            }
            match byte[0] {
                b'\r' => {}
                b'\n' => {
                    self.pending_spaces = POR_LINE_LEN.saturating_sub(self.pos);
                    self.pos = 0;
                }
                byte => {
                    self.pos += 1;
                    return Ok(byte);
                }
            }
        }
    }

    fn read_n_raw(&mut self, n: usize) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(self.read_byte()?);
        }
        Ok(out)
    }

    // Read one byte and map it through byte2char.
    fn read_char(&mut self) -> Result<u8> {
        let b = self.read_byte()?;
        Ok(self.byte2char[b as usize])
    }

    // Read n mapped chars.
    fn read_chars(&mut self, n: usize) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(self.read_char()?);
        }
        Ok(out)
    }

    // Initialise byte2char from the 256-byte reverse-lookup in the file.
    // reverse_lookup[i] = file byte that represents POR table position i.
    // byte2char[file_byte] = ASCII char for that byte.
    fn set_char_table(&mut self, reverse_lookup: &[u8; 256]) {
        self.byte2char = [0u8; 256];
        for i in 0..256usize {
            let ch = POR_ASCII_LOOKUP[i];
            if ch != 0 {
                self.byte2char[reverse_lookup[i] as usize] = ch;
            }
        }
        // Space byte: table position 126 → ' '
        self.space = reverse_lookup[126];
        // Make sure '0' fills in for any unmapped bytes so we don't crash
        // on '0' padding bytes (which have no por_ascii_lookup entry).
        self.byte2char[reverse_lookup[64] as usize] = b'0';
    }

    // Read a base-30 double (terminated by '/').  Returns NaN for "*.".
    fn read_double(&mut self) -> Result<f64> {
        let c = self.read_char()?;
        self.read_double_peek(c)
    }

    fn read_double_peek(&mut self, first: u8) -> Result<f64> {
        if first == b'*' {
            let c2 = self.read_char()?;
            if c2 == b'.' {
                return Ok(f64::NAN);
            }
            return Err(Error::ParseError(format!(
                "POR: expected '.' after '*', got '{}'",
                c2 as char
            )));
        }
        let mut chars = vec![first];
        loop {
            let c = self.read_char()?;
            if c == b'/' {
                break;
            }
            chars.push(c);
        }
        parse_base30_double(&chars)
    }

    fn read_integer(&mut self) -> Result<u64> {
        let v = self.read_double()?;
        if v.is_nan() || v < 0.0 || v > u64::MAX as f64 {
            return Err(Error::ParseError(format!("POR: invalid integer: {}", v)));
        }
        Ok(v as u64)
    }

    // Read a string field: <base30_len>/<n_bytes> (mapped through byte2char).
    fn read_string_field(&mut self) -> Result<String> {
        let len = self.read_integer()? as usize;
        self.read_text(len)
    }

    // Read `len` characters of text, without the spaces it is padded with: an
    // empty string is written as one space.
    fn read_text(&mut self, len: usize) -> Result<String> {
        let raw = self.read_chars(len)?;
        let text = String::from_utf8_lossy(&raw);
        Ok(text.trim_end_matches(' ').to_string())
    }

    // Like read_double but returns None if first char is 'Z' (end-of-data).
    fn maybe_read_double(&mut self) -> Result<Option<f64>> {
        let c = self.read_char()?;
        if c == b'Z' {
            return Ok(None);
        }
        Ok(Some(self.read_double_peek(c)?))
    }

    // Like read_string_field but returns None if first char is 'Z'.
    fn maybe_read_string_field(&mut self) -> Result<Option<String>> {
        let c = self.read_char()?;
        if c == b'Z' {
            return Ok(None);
        }
        let len = self.read_double_peek(c)? as usize;
        self.read_text(len).map(Some)
    }
}

// ─── Base-30 parser ───────────────────────────────────────────────────────────

// Parse a base-30 encoded number from chars (the '/' terminator is already stripped).
// Format: [-] integer_digits [. frac_digits] [+|- exp_digits]
// Missing = "*." (handled by caller).
fn parse_base30_double(chars: &[u8]) -> Result<f64> {
    base30::parse(chars).map_err(|e| Error::ParseError(format!("POR: {e}")))
}

// ─── Format class ─────────────────────────────────────────────────────────────

/// Some SPSS versions shift date/time format codes by 82.
fn por_format_code(code: u32) -> u32 {
    if code > 82 {
        code - 82
    } else {
        code
    }
}

fn format_class_from_por_type(code: u32) -> Option<FormatClass> {
    match por_format_code(code) {
        20 | 23 | 24 | 38 | 39 => Some(FormatClass::Date),
        21 => Some(FormatClass::Time),
        22 | 41 => Some(FormatClass::DateTime),
        25 => Some(FormatClass::Duration),
        _ => None,
    }
}

// ─── Reader: parse metadata + data ───────────────────────────────────────────

/// The rows `opts` asks for. A portable file can only be read from its start,
/// value by value, so they are read at once, as one batch: none if there are
/// no rows.
pub(crate) fn batches(source: &dyn ReadSource, opts: &ScanOptions) -> ReadResult<Batches> {
    let mut stream = PorStream::new(BufReader::with_capacity(1 << 20, source.open_reader()?));
    let variables = read_por_header(&mut stream)?.variables;
    let names: Vec<&str> = variables.iter().map(|v| v.name.as_str()).collect();
    let selected = select_columns(&names, opts)?;

    // A column for each variable, if it was asked for.
    let mut columns: Vec<Option<ColumnReader>> = variables.iter().map(|_| None).collect();
    for &i in &selected {
        columns[i] = Some(ColumnReader::new(&variables[i], opts));
    }
    let rows = read_por_data(&mut stream, &variables, &mut columns, opts)?;

    let arrays: Vec<Option<ArrayRef>> = columns
        .into_iter()
        .map(|column| column.map(ColumnReader::finish))
        .collect();
    let (fields, arrays): (Vec<Field>, Vec<ArrayRef>) = selected
        .iter()
        .filter_map(|&i| {
            let array = arrays[i].clone()?;
            Some((Field::new(names[i], array.data_type().clone(), true), array))
        })
        .unzip();
    let schema = Arc::new(Schema::new(fields));
    let batch = if rows > 0 {
        Some(RecordBatch::try_new(Arc::clone(&schema), arrays)?)
    } else {
        None
    };
    Ok(Batches::new(schema, batch.into_iter().map(Ok)))
}

/// What a file says about its data, without reading it.
pub fn read_por_metadata(source: &dyn ReadSource) -> Result<PorMetadata> {
    read_por_header(&mut PorStream::new(BufReader::with_capacity(
        1 << 16,
        source.open_reader()?,
    )))
}

/// Parse everything before the data: vanity, character table, signature and
/// the tagged metadata records. Leaves `stream` at the first data value.
fn read_por_header<R: Read>(stream: &mut PorStream<R>) -> Result<PorMetadata> {
    // 1. Vanity (5 × 40 = 200 logical bytes).
    let vanity = stream.read_n_raw(200)?;
    // File label is in vanity row 1 (bytes 40-79), positions 20-39 of that row.
    let label_bytes = &vanity[60..80]; // vanity[1][20..40]
    let file_label = String::from_utf8_lossy(label_bytes)
        .trim_end_matches(' ')
        .to_string();

    // 2. 256-byte reverse lookup table.
    let raw_lookup = stream.read_n_raw(256)?;
    let mut lookup = [0u8; 256];
    lookup.copy_from_slice(&raw_lookup);
    stream.set_char_table(&lookup);

    // 3. Verify "SPSSPORT" signature.
    let sig_bytes = stream.read_chars(8)?;
    if sig_bytes != b"SPSSPORT" {
        return Err(Error::ParseError(format!(
            "not a POR file: signature {:?}",
            String::from_utf8_lossy(&sig_bytes)
        )));
    }

    // 4. Version byte + date string + time string.
    let _version_byte = stream.read_char()?;
    let _date = stream.read_string_field()?;
    let _time = stream.read_string_field()?;

    // 5. Tag dispatch loop (metadata records).
    let mut variables: Vec<PorVariable> = Vec::new();

    loop {
        let tag = stream.read_char()?;
        match tag {
            b'1'..=b'3' => {
                // product/author/sub-product ID strings
                let _ = stream.read_string_field()?;
            }
            b'4' => {
                // variable count
                let _ = stream.read_integer()?;
            }
            b'5' => {
                // precision, in base-30 digits
                let _ = stream.read_integer()?;
            }
            b'6' => {
                // case weight variable name
                let _ = stream.read_string_field()?;
            }
            b'7' => {
                // variable record: width, name, print_format(3), write_format(3)
                let width = stream.read_integer()? as u32;
                let name = stream.read_string_field()?;
                let pft = stream.read_integer()? as u32;
                let pfw = stream.read_integer()? as u32;
                let pfd = stream.read_integer()? as u32;
                for _write_format in 0..3 {
                    let _ = stream.read_integer()?;
                }
                let format_class = if width == 0 {
                    format_class_from_por_type(pft)
                } else {
                    None
                };
                variables.push(PorVariable {
                    name,
                    width,
                    print_format_type: pft,
                    print_format_width: pfw,
                    print_format_decimals: pfd,
                    label: None,
                    format_class,
                    missing: PorMissing::default(),
                    value_labels: Vec::new(),
                });
            }
            b'8' => {
                // single missing value of the last variable
                let var = last_variable(&mut variables, tag)?;
                if var.is_string() {
                    let value = stream.read_string_field()?;
                    var.missing.strings.push(value);
                } else {
                    let value = stream.read_double()?;
                    var.missing.values.push(value);
                }
            }
            b'9' => {
                // LO THRU x
                let hi = stream.read_double()?;
                let var = last_variable(&mut variables, tag)?;
                var.missing.ranges.push((f64::NEG_INFINITY, hi));
            }
            b'A' => {
                // x THRU HI
                let lo = stream.read_double()?;
                let var = last_variable(&mut variables, tag)?;
                var.missing.ranges.push((lo, f64::INFINITY));
            }
            b'B' => {
                // missing value range: lo THRU hi
                let var = last_variable(&mut variables, tag)?;
                if var.is_string() {
                    // SPSS has no string ranges; keep both ends as values.
                    let lo = stream.read_string_field()?;
                    let hi = stream.read_string_field()?;
                    var.missing.strings.extend([lo, hi]);
                } else {
                    let lo = stream.read_double()?;
                    let hi = stream.read_double()?;
                    var.missing.ranges.push((lo, hi));
                }
            }
            b'C' => {
                // variable label
                let label = stream.read_string_field()?;
                let var = last_variable(&mut variables, tag)?;
                var.label = Some(label);
            }
            b'D' => {
                // value labels: n_vars, [var_names], n_labels, [key, label]...
                let n_vars = stream.read_integer()?;
                let mut targets = Vec::new();
                for _ in 0..n_vars {
                    let vname = stream.read_string_field()?;
                    if let Some(i) = variables.iter().position(|v| v.name == vname) {
                        targets.push(i);
                    }
                }
                // All variables in one record share a type; take it from the first.
                let is_string = targets.first().is_some_and(|&i| variables[i].is_string());
                let n_labels = stream.read_integer()?;
                let mut labels = Vec::new();
                for _ in 0..n_labels {
                    let key = if is_string {
                        PorLabelKey::Str(stream.read_string_field()?)
                    } else {
                        PorLabelKey::Double(stream.read_double()?)
                    };
                    labels.push((key, stream.read_string_field()?));
                }
                for i in targets {
                    variables[i].value_labels.extend(labels.iter().cloned());
                }
            }
            b'E' => {
                // document record: n_lines, [strings]
                let n = stream.read_integer()?;
                for _ in 0..n {
                    let _ = stream.read_string_field()?;
                }
            }
            b'F' => break, // start of data
            _ => {
                return Err(Error::ParseError(format!(
                    "POR: unexpected tag '{}' (0x{:02x})",
                    tag as char, tag
                )));
            }
        }
    }

    Ok(PorMetadata {
        file_label,
        table: variables.iter().map(describe).collect(),
        variables,
    })
}

/// The variable a missing-value or label record applies to: the last one.
fn last_variable(variables: &mut [PorVariable], tag: u8) -> Result<&mut PorVariable> {
    variables.last_mut().ok_or_else(|| {
        Error::ParseError(format!("POR: record '{}' before any variable", tag as char))
    })
}

/// The values of a column read so far.
enum Values {
    Float(Float64Builder),
    Date(Date32Builder),
    DateTime(TimestampMillisecondBuilder),
    Time(Time64NanosecondBuilder),
    Duration(DurationMicrosecondBuilder),
    Text(StringViewBuilder),
}

/// Reads the values of one variable into a column.
struct ColumnReader<'a> {
    values: Values,
    /// The variable's user-defined missing values, if they read as null.
    missing: Option<&'a PorMissing>,
    null_if_empty: bool,
    number_labels: NumberLabels,
    text_labels: HashMap<&'a str, &'a str>,
    /// Reused to write numbers out as text.
    buf: String,
}

impl<'a> ColumnReader<'a> {
    fn new(var: &'a PorVariable, opts: &ScanOptions) -> Self {
        let labels: &[_] = if opts.value_labels_as_strings {
            &var.value_labels
        } else {
            &[]
        };
        let values = if var.is_string() || !labels.is_empty() {
            Values::Text(StringViewBuilder::new())
        } else {
            match var.format_class {
                Some(FormatClass::Date) => Values::Date(Date32Builder::new()),
                Some(FormatClass::DateTime) => Values::DateTime(TimestampMillisecondBuilder::new()),
                Some(FormatClass::Time) => Values::Time(Time64NanosecondBuilder::new()),
                Some(FormatClass::Duration) => Values::Duration(DurationMicrosecondBuilder::new()),
                None => Values::Float(Float64Builder::new()),
            }
        };
        Self {
            values,
            missing: (!opts.keep_user_missing).then_some(&var.missing),
            null_if_empty: opts.missing_string_as_null,
            number_labels: labels
                .iter()
                .filter_map(|(key, label)| match key {
                    PorLabelKey::Double(v) => Some((*v, label.clone())),
                    PorLabelKey::Str(_) => None,
                })
                .collect(),
            text_labels: labels
                .iter()
                .filter_map(|(key, label)| match key {
                    PorLabelKey::Str(s) => Some((s.as_str(), label.as_str())),
                    PorLabelKey::Double(_) => None,
                })
                .collect(),
            buf: String::new(),
        }
    }

    fn push_text(&mut self, text: &str) {
        let Values::Text(out) = &mut self.values else {
            return;
        };
        let missing = self.missing.is_some_and(|m| m.is_missing_str(text));
        if missing || (self.null_if_empty && text.is_empty()) {
            out.append_null();
        } else {
            out.append_value(self.text_labels.get(text).copied().unwrap_or(text));
        }
    }

    fn push_number(&mut self, number: f64) -> Result<()> {
        // NaN is the system-missing value.
        let missing = number.is_nan() || self.missing.is_some_and(|m| m.is_missing_num(number));
        let value = (!missing).then_some(number);
        match &mut self.values {
            Values::Float(out) => out.append_option(value),
            Values::Date(out) => out.append_option(value.map(spss_date_to_days)),
            Values::DateTime(out) => out.append_option(value.map(spss_datetime_to_millis)),
            Values::Time(out) => out.append_option(value.map(spss_time_to_nanos)),
            Values::Duration(out) => {
                out.append_option(value.map(spss_duration_to_micros).transpose()?)
            }
            Values::Text(out) => match value {
                Some(value) => self.number_labels.append(value, &mut self.buf, out),
                None => out.append_null(),
            },
        }
        Ok(())
    }

    fn finish(self) -> ArrayRef {
        match self.values {
            Values::Float(mut out) => Arc::new(out.finish()),
            Values::Date(mut out) => Arc::new(out.finish()),
            Values::DateTime(mut out) => Arc::new(out.finish()),
            Values::Time(mut out) => Arc::new(out.finish()),
            Values::Duration(mut out) => Arc::new(out.finish()),
            Values::Text(mut out) => Arc::new(out.finish()),
        }
    }
}

/// Read the rows `opts` asks for into `columns`, one per variable, and return
/// how many there are.
fn read_por_data<R: Read>(
    stream: &mut PorStream<R>,
    variables: &[PorVariable],
    columns: &mut [Option<ColumnReader>],
    opts: &ScanOptions,
) -> Result<usize> {
    if variables.is_empty() {
        return Ok(0);
    }
    let end = opts
        .offset
        .saturating_add(opts.n_rows.unwrap_or(usize::MAX));
    let mut row = 0;
    while row < end {
        for (i, (var, column)) in variables.iter().zip(columns.iter_mut()).enumerate() {
            let column = column.as_mut().filter(|_| row >= opts.offset);
            let found = if var.is_string() {
                let text = stream.maybe_read_string_field()?;
                if let (Some(text), Some(column)) = (&text, column) {
                    column.push_text(text);
                }
                text.is_some()
            } else {
                let number = stream.maybe_read_double()?;
                if let (Some(number), Some(column)) = (number, column) {
                    column.push_number(number)?;
                }
                number.is_some()
            };
            if !found {
                // 'Z' where a row would start marks the end of the data.
                if i == 0 {
                    return Ok(row.saturating_sub(opts.offset));
                }
                return Err(Error::ParseError("POR: Z in middle of row".into()));
            }
        }
        row += 1;
    }
    Ok(row.saturating_sub(opts.offset))
}

/// What the file says about a variable, its missing values and value labels
/// written as those of a .sav.
fn describe(var: &PorVariable) -> VariableMetadata {
    let value_labels = var.value_labels.iter().map(|(key, label)| {
        let value = match key {
            PorLabelKey::Double(v) => v.to_string(),
            PorLabelKey::Str(s) => s.clone(),
        };
        (value, label.clone())
    });
    VariableMetadata {
        name: var.name.clone(),
        label: var.label.clone().filter(|label| !label.is_empty()),
        format: super::format_string(
            por_format_code(var.print_format_type),
            var.print_format_width,
            var.print_format_decimals,
        ),
        is_string: var.is_string(),
        value_labels: value_labels.collect(),
        // Portable files have no display width; ReadStat uses the print width.
        display_width: Some(var.print_format_width as i32),
        missing_values: if var.is_string() {
            var.missing.strings.clone()
        } else {
            var.missing.values.iter().map(f64::to_string).collect()
        },
        missing_range: var.missing.ranges.first().copied(),
        ..VariableMetadata::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stream of `bytes` whose characters stand for themselves, as in the
    /// files SPSS writes.
    fn stream(bytes: &[u8]) -> PorStream<&[u8]> {
        let mut table = [b'0'; 256];
        for (byte, &ch) in table.iter_mut().zip(&POR_ASCII_LOOKUP) {
            if ch != 0 {
                *byte = ch;
            }
        }
        let mut stream = PorStream::new(bytes);
        stream.set_char_table(&table);
        stream
    }

    #[test]
    fn text_has_no_padding() {
        // An empty string is written as a space.
        let mut stream = stream(b"1/ 5/ ab  Z");
        assert_eq!(stream.read_string_field().unwrap(), "");
        assert_eq!(
            stream.maybe_read_string_field().unwrap().as_deref(),
            Some(" ab")
        );
        assert_eq!(stream.maybe_read_string_field().unwrap(), None);
    }

    #[test]
    fn short_lines_are_padded_to_80_characters() {
        // The spaces of one line don't count for the next.
        let mut stream = stream(b"a\r\nb\nc");
        let text: String = (0..161)
            .map(|_| char::from(stream.read_char().unwrap()))
            .collect();
        assert_eq!(text, format!("{:80}{:80}c", "a", "b"));
    }

    #[test]
    fn full_lines_are_joined() {
        let line = "x".repeat(80);
        let mut stream = stream(line.as_bytes()).inner.chain(&b"\r\ny"[..]);
        let mut stream = PorStream::new(&mut stream);
        stream.byte2char[usize::from(b'x')] = b'x';
        assert_eq!(
            stream.read_chars(81).unwrap(),
            format!("{line}y").as_bytes()
        );
    }
}
