use crate::ScanOptions;
use crate::diagnostics::DateTally;
use crate::distinct::DistinctTexts;
use crate::error::ReadResult;
use crate::output::{
    Batches, NumberLabels, append_number, append_text, select_columns, text_field,
};
use crate::source::ReadSource;
use crate::spss::base30;
use crate::spss::columns::number_labels;
use crate::spss::error::{Error, Result};
use crate::spss::types::{ValueLabelKey, ValueLabels};
use crate::spss::{spss_days, spss_time, time_kind_of_format};
use crate::text_utils::up_to_nul;
use crate::times::TimeKind;
use crate::variables::{Code, SharedLabels, VariableMetadata, label_field};
use arrow_array::builder::Float64Builder;
use arrow_array::{ArrayRef, RecordBatch};
use arrow_schema::{DataType, Field, Schema};
use std::collections::HashMap;
use std::io::{BufReader, Read};
use std::rc::Rc;
use std::sync::Arc;

// ─── Constants ────────────────────────────────────────────────────────────────

const POR_LINE_LEN: usize = 80;

// ─── SPSS POR character table ─────────────────────────────────────────────────

/// The first position in a file's character table that [`POR_CHARS`] covers.
const POR_CHARS_START: usize = 64;

/// The characters of portable files, from position 64 of the character table.
/// Where SPSS has an ASCII character for another one (`|` at 143 for `¦`,
/// `` ` `` at 149 for `‘`, `#` at 151 for `£`, `'` at 153 for `’`), it is the
/// ASCII one, as in ReadStat.
const POR_CHARS: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz \
.<(+|&[]!$*);^-/|,%_>?`:#@'=\"\u{2264}\u{25A1}\u{B1}\u{25A0}\u{B0}\u{2020}~\u{2013}\u{2514}\
\u{250C}\u{2265}\u{2070}\u{B9}\u{B2}\u{B3}\u{2074}\u{2075}\u{2076}\u{2077}\u{2078}\u{2079}\
\u{2518}\u{2510}\u{2260}\u{2014}\u{207D}\u{207E}\u{2E38}{}\\\u{A2}\u{2022}";

// ─── Variable / Metadata ──────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct PorVariable {
    pub name: String,
    pub width: u32,
    pub print_format_type: u32,
    pub print_format_width: u32,
    pub print_format_decimals: u32,
    pub label: Option<String>,
    pub time_kind: Option<TimeKind>,
    /// User-defined missing values; read as null.
    pub missing: PorMissing,
    /// Value labels, in file order, shared with the other variables that have
    /// the same.
    pub value_labels: Arc<ValueLabels>,
}

impl PorVariable {
    fn is_string(&self) -> bool {
        self.width > 0
    }

    /// Its label, if it has one.
    fn label(&self) -> Option<&str> {
        self.label.as_deref().filter(|label| !label.is_empty())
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

#[derive(Debug, Clone)]
pub struct PorMetadata {
    pub file_label: String,
    pub variables: Vec<PorVariable>,
}

impl PorMetadata {
    /// What the file says about each variable.
    pub fn described_variables(&self) -> Vec<VariableMetadata> {
        let mut sets = SharedLabels::new();
        let variables = self.variables.iter().map(|variable| VariableMetadata {
            value_labels: sets.get(
                Arc::as_ptr(&variable.value_labels),
                &*variable.value_labels,
                Code::from,
            ),
            ..describe(variable)
        });
        variables.collect()
    }
}

// ─── Line-aware byte stream ───────────────────────────────────────────────────

struct PorStream<R: Read> {
    inner: R,
    pos: usize,
    pending_spaces: usize,
    space: u8,
    /// What the file's bytes stand for.
    chars: [char; 256],
    /// The digits of the number being read, kept as there are many numbers.
    digits: Vec<u8>,
}

impl<R: Read> PorStream<R> {
    fn new(inner: R) -> Self {
        Self {
            inner,
            pos: 0,
            pending_spaces: 0,
            space: b' ',
            chars: [char::REPLACEMENT_CHARACTER; 256],
            digits: Vec::new(),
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
                return Err(Error::unexpected_end());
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
        let mut out = Vec::with_capacity(crate::source::capacity(n));
        for _ in 0..n {
            out.push(self.read_byte()?);
        }
        Ok(out)
    }

    // Read a character of the file's syntax, all of which are ASCII: another
    // one is 0.
    fn read_char(&mut self) -> Result<u8> {
        let byte = self.read_byte()?;
        Ok(u8::try_from(self.chars[usize::from(byte)])
            .ok()
            .filter(u8::is_ascii)
            .unwrap_or(0))
    }

    // Set the characters of the file's bytes from the table in its header:
    // `table[i]` is the byte that stands for the character at position `i`. A
    // byte at several positions (as writers put '0' at those they don't use)
    // is the first of them, but '0' in any case.
    fn set_char_table(&mut self, table: &[u8; 256]) {
        self.chars = [char::REPLACEMENT_CHARACTER; 256];
        let positions = table[POR_CHARS_START..].iter().zip(POR_CHARS.chars());
        // Backwards, so that the first position is the one that is kept.
        for (&byte, ch) in positions.collect::<Vec<_>>().into_iter().rev() {
            self.chars[usize::from(byte)] = ch;
        }
        self.chars[usize::from(table[POR_CHARS_START])] = '0';
        self.space = table[126];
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
            return Err(Error::Parse(format!(
                "POR: expected '.' after '*', got '{}'",
                c2 as char
            )));
        }
        self.digits.clear();
        self.digits.push(first);
        loop {
            let c = self.read_char()?;
            if c == b'/' {
                break;
            }
            self.digits.push(c);
        }
        parse_base30_double(&self.digits)
    }

    fn read_integer(&mut self) -> Result<u32> {
        parse_integer(self.read_double()?)
    }

    // Read a string field: <base30_len>/<n_bytes>.
    fn read_string_field(&mut self) -> Result<String> {
        let len = self.read_integer()?;
        self.read_text(len)
    }

    // Read `len` characters of text, without the spaces it is padded with: an
    // empty string is written as one space.
    fn read_text(&mut self, len: u32) -> Result<String> {
        let mut text = String::new();
        for _ in 0..len {
            text.push(self.chars[usize::from(self.read_byte()?)]);
        }
        text.truncate(text.trim_end_matches(' ').len());
        Ok(text)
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
        let len = parse_integer(self.read_double_peek(c)?)?;
        self.read_text(len).map(Some)
    }
}

// ─── Base-30 parser ───────────────────────────────────────────────────────────

// Parse a base-30 encoded number from chars (the '/' terminator is already stripped).
// Format: [-] integer_digits [. frac_digits] [+|- exp_digits]
// Missing = "*." (handled by caller).
fn parse_base30_double(chars: &[u8]) -> Result<f64> {
    base30::parse(chars).map_err(|e| Error::Parse(format!("POR: {e}")))
}

/// `number` as a count, length or code, all of which fit in an `i32` too.
fn parse_integer(number: f64) -> Result<u32> {
    if number.fract() == 0.0 && (0.0..=f64::from(i32::MAX)).contains(&number) {
        Ok(number as u32)
    } else {
        Err(Error::Parse(format!("POR: invalid integer: {number}")))
    }
}

// ─── Format class ─────────────────────────────────────────────────────────────

/// Some SPSS versions shift date/time format codes by 82.
fn por_format_code(code: u32) -> u32 {
    if code > 82 { code - 82 } else { code }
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

    // The labels in use, by where their set is: many variables can have one.
    let mut sets = HashMap::new();
    // A column for each variable, if it was asked for.
    let mut columns: Vec<Option<ColumnReader>> = variables.iter().map(|_| None).collect();
    for &i in &selected {
        let variable = &variables[i];
        let set = &variable.value_labels;
        let labels = (opts.value_labels_as_strings && !set.is_empty()).then(|| {
            let labels = sets.entry(Arc::as_ptr(set));
            Rc::clone(labels.or_insert_with(|| Rc::new(Labels::new(set))))
        });
        columns[i] = Some(ColumnReader::new(i, variable, labels, opts));
    }
    let rows = read_por_data(&mut stream, &variables, &mut columns, opts)?;

    let columns: Vec<Option<(Field, ArrayRef)>> = columns
        .into_iter()
        .zip(&variables)
        .map(|(column, variable)| column.map(|column| column.finish(variable)))
        .collect();
    let (fields, arrays): (Vec<Field>, Vec<ArrayRef>) =
        selected.iter().filter_map(|&i| columns[i].clone()).unzip();
    let schema = Arc::new(Schema::new(fields));
    let batch = if rows > 0 {
        Some(RecordBatch::try_new(Arc::clone(&schema), arrays)?)
    } else {
        None
    };
    Ok(Batches::new(schema, Some(rows), batch.into_iter().map(Ok)))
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
    let file_label = String::from_utf8_lossy(up_to_nul(label_bytes))
        .trim_end_matches(' ')
        .to_string();

    // 2. 256-byte reverse lookup table.
    let raw_lookup = stream.read_n_raw(256)?;
    let mut lookup = [0u8; 256];
    lookup.copy_from_slice(&raw_lookup);
    stream.set_char_table(&lookup);

    // 3. Verify "SPSSPORT" signature.
    let sig_bytes = (0..8)
        .map(|_| stream.read_char())
        .collect::<Result<Vec<u8>>>()?;
    if sig_bytes != b"SPSSPORT" {
        return Err(Error::NotSpss);
    }

    // 4. Version byte + date string + time string.
    let _version_byte = stream.read_char()?;
    let _date = stream.read_string_field()?;
    let _time = stream.read_string_field()?;

    // 5. Tag dispatch loop (metadata records).
    let mut variables: Vec<PorVariable> = Vec::new();
    let mut recorded_variables = 0;

    loop {
        let tag = stream.read_char()?;
        match tag {
            b'1'..=b'3' => {
                // product/author/sub-product ID strings
                let _ = stream.read_string_field()?;
            }
            b'4' => {
                // variable count
                recorded_variables = stream.read_integer()?;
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
                let width = stream.read_integer()?;
                let name = stream.read_string_field()?;
                let pft = stream.read_integer()?;
                let pfw = stream.read_integer()?;
                let pfd = stream.read_integer()?;
                for _write_format in 0..3 {
                    let _ = stream.read_integer()?;
                }
                let time_kind = if width == 0 {
                    time_kind_of_format(por_format_code(pft))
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
                    time_kind,
                    missing: PorMissing::default(),
                    value_labels: Arc::default(),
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
                        ValueLabelKey::Str(stream.read_string_field()?)
                    } else {
                        ValueLabelKey::Double(stream.read_double()?)
                    };
                    labels.push((key, stream.read_string_field()?));
                }
                let labels = Arc::new(labels);
                for i in targets {
                    let all = &mut variables[i].value_labels;
                    if all.is_empty() {
                        *all = Arc::clone(&labels);
                    } else {
                        // It has some of another record.
                        Arc::make_mut(all).extend(labels.iter().cloned());
                    }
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
                return Err(Error::Parse(format!(
                    "POR: unexpected tag '{}' (0x{:02x})",
                    tag as char, tag
                )));
            }
        }
    }

    if variables.len() != recorded_variables as usize {
        return Err(Error::Parse(format!(
            "POR: expected {recorded_variables} variables (as the header records), found {}",
            variables.len()
        )));
    }
    Ok(PorMetadata {
        file_label,
        variables,
    })
}

/// The variable a missing-value or label record applies to: the last one.
fn last_variable(variables: &mut [PorVariable], tag: u8) -> Result<&mut PorVariable> {
    variables
        .last_mut()
        .ok_or_else(|| Error::Parse(format!("POR: record '{}' before any variable", tag as char)))
}

/// The values of a column read so far.
enum Values {
    Float(Float64Builder),
    Date(Float64Builder, DateTally),
    /// Times other than dates.
    Time(TimeKind, Float64Builder),
    Text(Box<DistinctTexts>),
}

/// A set of value labels, to look values up in.
struct Labels<'a> {
    numbers: NumberLabels,
    texts: HashMap<&'a str, &'a str>,
}

impl<'a> Labels<'a> {
    fn new(set: &'a ValueLabels) -> Self {
        let texts = set.iter().filter_map(|(key, label)| match key {
            ValueLabelKey::Str(value) => Some((value.as_str(), label.as_str())),
            ValueLabelKey::Double(_) => None,
        });
        Self {
            numbers: number_labels(set),
            texts: texts.collect(),
        }
    }
}

/// Whether a number is null, given the variable's `missing` values, if they are.
fn is_null(number: f64, missing: Option<&PorMissing>) -> bool {
    // NaN is the system-missing value.
    number.is_nan() || missing.is_some_and(|m| m.is_missing_num(number))
}

/// Reads the values of one variable into a column.
struct ColumnReader<'a> {
    values: Values,
    /// The variable's user-defined missing values, if they read as null.
    missing: Option<&'a PorMissing>,
    null_if_empty: bool,
    labels: Option<Rc<Labels<'a>>>,
    /// Reused to write numbers out as text.
    buf: String,
}

impl<'a> ColumnReader<'a> {
    /// The reader of variable `i`, which is `var`.
    fn new(
        i: usize,
        var: &'a PorVariable,
        labels: Option<Rc<Labels<'a>>>,
        opts: &ScanOptions,
    ) -> Self {
        let missing = (!opts.keep_user_missing).then_some(&var.missing);
        let labels = labels.filter(|labels| {
            var.is_string() || labels.numbers.apply(|value| is_null(value, missing))
        });
        let values = if var.is_string() || labels.is_some() {
            Values::Text(Box::new(DistinctTexts::new(0)))
        } else {
            match var.time_kind.filter(|_| !opts.times_as_numbers) {
                Some(TimeKind::Date) => {
                    let tally = DateTally::new(opts.diagnostics.as_ref(), i, &var.name);
                    Values::Date(Float64Builder::new(), tally)
                }
                Some(kind) => Values::Time(kind, Float64Builder::new()),
                None => Values::Float(Float64Builder::new()),
            }
        };
        Self {
            values,
            missing,
            null_if_empty: opts.missing_string_as_null,
            labels,
            buf: String::new(),
        }
    }

    fn push_text(&mut self, text: &str) {
        let Values::Text(texts) = &mut self.values else {
            return;
        };
        texts.push(text.as_bytes(), |_, out| {
            if self.missing.is_some_and(|m| m.is_missing_str(text)) {
                out.append_null();
            } else {
                let label = self.labels.as_ref().and_then(|l| l.texts.get(text));
                append_text(text, label.copied(), self.null_if_empty, out);
            }
        });
    }

    fn push_number(&mut self, number: f64) {
        let value = (!is_null(number, self.missing)).then_some(number);
        match &mut self.values {
            Values::Float(out) => out.append_option(value),
            Values::Date(out, tally) => {
                let days = value.map(spss_days);
                days.inspect(|&days| tally.record(days));
                out.append_option(days.map(f64::floor));
            }
            Values::Time(kind, out) => {
                out.append_option(value.map(|value| spss_time(*kind, value)))
            }
            Values::Text(texts) => match value {
                Some(value) => texts.push(&value.to_ne_bytes(), |_, out| match &self.labels {
                    Some(labels) => labels.numbers.append(value, &mut self.buf, out),
                    None => append_number(value, &mut self.buf, out),
                }),
                None => texts.push_null(),
            },
        }
    }

    /// The column of `variable`.
    fn finish(self, variable: &PorVariable) -> (Field, ArrayRef) {
        let name = &variable.name;
        let number_field = || Field::new(name, DataType::Float64, true);
        let (field, array): (Field, ArrayRef) = match self.values {
            Values::Float(mut out) => (number_field(), Arc::new(out.finish())),
            Values::Date(mut out, _) => {
                let field = TimeKind::Date.mark(number_field());
                (field, Arc::new(out.finish()))
            }
            Values::Time(kind, mut out) => (kind.mark(number_field()), Arc::new(out.finish())),
            Values::Text(texts) => (text_field(name), texts.finish()),
        };
        (label_field(field, variable.label()), array)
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
                    column.push_number(number);
                }
                number.is_some()
            };
            if !found {
                // 'Z' where a row would start marks the end of the data.
                if i == 0 {
                    return Ok(row.saturating_sub(opts.offset));
                }
                return Err(Error::Parse("POR: Z in middle of row".into()));
            }
        }
        row += 1;
    }
    Ok(row.saturating_sub(opts.offset))
}

/// What the file says about a variable, except for its value labels, its
/// missing values like those of a .sav.
fn describe(var: &PorVariable) -> VariableMetadata {
    VariableMetadata {
        name: var.name.clone(),
        label: var.label().map(str::to_string),
        format: super::format_string(
            por_format_code(var.print_format_type),
            var.print_format_width,
            var.print_format_decimals,
        ),
        is_string: var.is_string(),
        // Portable files have no display width; ReadStat uses the print width.
        display_width: Some(var.print_format_width as i32),
        missing_values: if var.is_string() {
            var.missing
                .strings
                .iter()
                .cloned()
                .map(Code::Text)
                .collect()
        } else {
            var.missing
                .values
                .iter()
                .copied()
                .map(Code::Number)
                .collect()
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
        for (byte, ch) in table[POR_CHARS_START..].iter_mut().zip(POR_CHARS.chars()) {
            // Others than ASCII as in Latin-1, if they are in it.
            *byte = u8::try_from(ch).unwrap_or(b'0');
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
    fn integers_are_whole_numbers_in_range() {
        // In base 30: 0, 30 and 2^31 - 1.
        for (text, number) in [("0/", 0), ("10/", 30), ("2SB6CS7/", i32::MAX as u32)] {
            assert_eq!(stream(text.as_bytes()).read_integer().unwrap(), number);
        }
        for text in ["1.F/", "-1/", "*.", "2SB6CS8/", "1+T/"] {
            assert!(stream(text.as_bytes()).read_integer().is_err(), "{text}");
        }
    }

    #[test]
    fn text_with_a_length_that_is_no_integer_is_an_error() {
        for field in ["1.F/ab", "-1/ab", "*.ab"] {
            assert!(stream(field.as_bytes()).read_string_field().is_err());
            assert!(stream(field.as_bytes()).maybe_read_string_field().is_err());
        }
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
        let file = format!("{line}\r\ny");
        let text = stream(file.as_bytes()).read_text(81).unwrap();
        assert_eq!(text, format!("{line}y"));
    }

    #[test]
    fn the_character_table_has_every_position() {
        // Positions as in PSPP's documentation of portable files.
        let at = |i: usize| POR_CHARS.chars().nth(i - POR_CHARS_START).unwrap();
        let expected = [
            (64, '0'),
            (74, 'A'),
            (100, 'a'),
            (126, ' '),
            (155, '"'),
            (156, '\u{2264}'),
            (162, '~'),
            (167, '\u{2070}'),
            (176, '\u{2079}'),
            (184, '{'),
            (186, '\\'),
            (187, '\u{A2}'),
            (188, '\u{2022}'),
        ];
        for (i, ch) in expected {
            assert_eq!(at(i), ch, "position {i}");
        }
        assert_eq!(POR_CHARS.chars().count(), 188 - 64 + 1);
    }

    #[test]
    fn characters_other_than_ascii_are_read() {
        // Unused positions of the table have '0' in it, which stays '0'. A
        // byte that isn't in the table stands for no character.
        let mut stream = stream(b"5/0\xB1\xA2\xB2\x01");
        let text = stream.read_string_field().unwrap();
        assert_eq!(text, "0\u{B1}\u{A2}\u{B2}\u{FFFD}");
    }
}
