//! Decoding a file into batches with the schema they're exported with.

use std::collections::HashSet;
use std::sync::Arc;

use arrow_array::cast::AsArray;
use arrow_array::types::{ArrowTimestampType, TimestampMicrosecondType, TimestampMillisecondType};
use arrow_array::{Array, ArrayRef, RecordBatch, RecordBatchOptions};
use arrow_schema::{ArrowError, DataType, Schema, SchemaRef, TimeUnit};
use polars_readstat_rs::{Diagnostics, ReadError, ReadStatFormat, readstat_batches};

use crate::error::ResultExt;
use crate::options::{MISSING_CODES_SUFFIX, MissingCodes, ReadOptions};

/// Decoded batches of the selected columns.
pub type Batches = Box<dyn Iterator<Item = Result<RecordBatch, ArrowError>> + Send>;

/// The batches of `path` and their schema: the selected columns, in the
/// requested order, each followed by its column of missing codes if it has
/// one. The read records its warnings in `diagnostics`.
pub fn read_batches(
    path: &str,
    format: ReadStatFormat,
    opts: &ReadOptions,
    diagnostics: Arc<Diagnostics>,
) -> savvy::Result<(Batches, SchemaRef)> {
    let scan = opts.scan_options(diagnostics)?;
    let mut batches = readstat_batches(path, format, &scan).r_err()?;
    let schema = batches.schema();
    check_unique_names(&schema)?;
    if let Some(MissingCodes::Columns(names)) = &opts.missing_codes {
        check_missing_code_columns(&schema, names)?;
    }

    // Decode the first batch now, so that what is wrong with it is this
    // call's error, not one r-polars wraps.
    let first = batches.next().transpose().r_err()?;
    let schema = Arc::new(with_utc_datetimes(&schema));
    let utc = Arc::clone(&schema);
    let batches = first
        .map(Ok)
        .into_iter()
        .chain(batches)
        .map(move |batch| label_utc(batch.map_err(external)?, &utc));
    Ok((Box::new(batches), schema))
}

fn external(e: ReadError) -> ArrowError {
    ArrowError::ExternalError(Box::new(e))
}

/// Error if two columns have the same name: a data frame can't hold them.
fn check_unique_names(schema: &Schema) -> savvy::Result<()> {
    let mut seen = HashSet::with_capacity(schema.fields().len());
    for field in schema.fields() {
        if !seen.insert(field.name()) {
            return Err(savvy::Error::new(format!(
                "the file has more than one column named {:?}",
                field.name()
            )));
        }
    }
    Ok(())
}

/// Error unless each of `names` got a column of missing codes: the parser
/// leaves out columns that can't have special or user-defined missing values.
fn check_missing_code_columns(schema: &Schema, names: &[String]) -> savvy::Result<()> {
    for name in names {
        if schema.column_with_name(name).is_none() {
            return Err(savvy::Error::new(format!(
                "`missing_codes` names column {name:?}, which doesn't exist"
            )));
        }
        let codes = format!("{name}{MISSING_CODES_SUFFIX}");
        if schema.column_with_name(&codes).is_none() {
            return Err(savvy::Error::new(format!(
                "`missing_codes` names column {name:?}, which can't have special or \
                 user-defined missing values: only numeric Stata and SAS columns and SPSS \
                 columns with user-defined missing values can"
            )));
        }
    }
    Ok(())
}

/// SAS, Stata and SPSS datetimes have no time zone. Declare them UTC, like
/// haven, so R shows the stored clock time instead of reading it as local
/// time.
fn with_utc_datetimes(schema: &Schema) -> Schema {
    let fields = schema.fields().iter().map(|field| {
        let field = field.as_ref().clone();
        match field.data_type() {
            DataType::Timestamp(unit, None) => {
                let utc = DataType::Timestamp(*unit, Some("UTC".into()));
                field.with_data_type(utc)
            }
            _ => field,
        }
    });
    Schema::new(fields.collect::<Vec<_>>())
}

/// `batch` with the types of `schema`: datetimes get their time zone, which
/// changes no value and copies none.
fn label_utc(batch: RecordBatch, schema: &SchemaRef) -> Result<RecordBatch, ArrowError> {
    let columns = batch
        .columns()
        .iter()
        .map(|column| match column.data_type() {
            DataType::Timestamp(TimeUnit::Millisecond, None) => {
                in_utc::<TimestampMillisecondType>(column)
            }
            DataType::Timestamp(TimeUnit::Microsecond, None) => {
                in_utc::<TimestampMicrosecondType>(column)
            }
            _ => Arc::clone(column),
        })
        .collect();
    let options = RecordBatchOptions::new().with_row_count(Some(batch.num_rows()));
    RecordBatch::try_new_with_options(Arc::clone(schema), columns, &options)
}

fn in_utc<T: ArrowTimestampType>(column: &ArrayRef) -> ArrayRef {
    Arc::new(column.as_primitive::<T>().clone().with_timezone("UTC"))
}
