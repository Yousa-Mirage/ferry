//! Opening a file's data for a read.

use std::collections::HashSet;
use std::sync::Arc;

use arrow_schema::Schema;
use ferry_core::{Batches, Diagnostics, ReadStatFormat, readstat_batches};

use crate::error::ResultExt;
use crate::options::{MISSING_CODES_SUFFIX, MissingCodes, ReadOptions};

/// The batches of `path`: the selected columns, in the requested order, each
/// followed by its column of missing codes if it has one, and the threads to
/// read them with. The read records its warnings in `diagnostics`.
pub fn read_batches(
    path: &str,
    format: ReadStatFormat,
    opts: &ReadOptions,
    diagnostics: Arc<Diagnostics>,
) -> savvy::Result<(Batches, usize)> {
    let scan = opts.scan_options(diagnostics)?;
    let batches = readstat_batches(path, format, &scan).r_err()?;
    let schema = batches.schema();
    check_unique_names(&schema)?;
    if let Some(MissingCodes::Columns(names)) = &opts.missing_codes {
        check_missing_code_columns(&schema, names)?;
    }
    Ok((batches, scan.thread_count()))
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
