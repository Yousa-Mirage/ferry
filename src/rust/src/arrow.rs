//! Export of decoded batches as an Arrow C stream.
//!
//! r-polars is a separately compiled library, so data crosses over through the
//! Arrow C Stream interface: we fill an `ArrowArrayStream` that R allocated
//! (via nanoarrow), and r-polars imports it with `as_polars_series()`. Each
//! stream element is a struct array whose fields are the selected columns.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};

use arrow_array::ffi_stream::FFI_ArrowArrayStream;
use arrow_array::{RecordBatch, RecordBatchReader};
use arrow_schema::{ArrowError, SchemaRef};

use crate::read::Batches;

/// Write a stream of `batches`, typed by `schema`, into the empty
/// `ArrowArrayStream` at `stream_addr`. Batches are decoded lazily, as the
/// consumer pulls them.
pub fn export_stream(batches: Batches, schema: SchemaRef, stream_addr: &str) -> savvy::Result<()> {
    let addr = parse_addr(stream_addr)?;
    let stream = FFI_ArrowArrayStream::new(Box::new(BatchReader { batches, schema }));

    // SAFETY: `addr` points to a live, empty ArrowArrayStream allocated by
    // nanoarrow on the R side. Writing without dropping the old value is
    // correct because an empty stream owns nothing (its release is NULL).
    unsafe { std::ptr::write(addr as *mut FFI_ArrowArrayStream, stream) };
    Ok(())
}

struct BatchReader {
    batches: Batches,
    schema: SchemaRef,
}

impl Iterator for BatchReader {
    type Item = Result<RecordBatch, ArrowError>;

    fn next(&mut self) -> Option<Self::Item> {
        // The consumer (r-polars) calls this through a C callback, outside of
        // savvy's own panic guard, so a panic must not unwind past here.
        let step = catch_unwind(AssertUnwindSafe(|| self.batches.next()));
        match step.unwrap_or_else(|p| Some(Err(panic_err(p))))? {
            Ok(batch) => Some(Ok(batch)),
            Err(e) => Some(Err(without_nuls(e))),
        }
    }
}

impl RecordBatchReader for BatchReader {
    fn schema(&self) -> SchemaRef {
        SchemaRef::clone(&self.schema)
    }
}

/// `e` as the stream can report it: as a C string, which can't hold a NUL (text
/// of a damaged file may).
fn without_nuls(e: ArrowError) -> ArrowError {
    let message = e.to_string();
    if message.contains('\0') {
        ArrowError::ExternalError(message.replace('\0', "").into())
    } else {
        e
    }
}

/// Parse an address produced by `nanoarrow_pointer_addr_chr()`.
fn parse_addr(s: &str) -> savvy::Result<usize> {
    let parsed = match s.strip_prefix("0x") {
        Some(hex) => usize::from_str_radix(hex, 16),
        None => s.parse::<usize>(),
    };
    match parsed {
        Ok(0) | Err(_) => Err(savvy::Error::new(format!("invalid stream address: {s:?}"))),
        Ok(addr) => Ok(addr),
    }
}

fn panic_err(payload: Box<dyn Any + Send>) -> ArrowError {
    let msg = payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_string());
    ArrowError::ExternalError(format!("reader panicked: {msg}").into())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use arrow_array::ffi_stream::RecordBatchStreamReader;
    use arrow_schema::{DataType, Field, Schema};

    use super::*;

    /// What a consumer gets from a stream of `batches` with one column `name`.
    fn import(name: &str, batches: Batches) -> Result<RecordBatchStreamReader, ArrowError> {
        let schema = Schema::new(vec![Field::new(name, DataType::Int8, true)]);
        let mut stream = FFI_ArrowArrayStream::empty();
        let addr = (&raw mut stream).addr().to_string();
        export_stream(batches, Arc::new(schema), &addr).unwrap();
        RecordBatchStreamReader::try_new(stream)
    }

    #[test]
    fn a_column_name_with_a_nul_is_an_error() {
        let error = import("a\0b", Box::new(std::iter::empty())).unwrap_err();
        assert!(error.to_string().contains("Null byte"), "{error}");
    }

    #[test]
    fn a_panic_while_decoding_is_an_error() {
        let batches = std::iter::from_fn(|| panic!("broken"));
        let error = import("a", Box::new(batches)).unwrap().next();
        let error = error.unwrap().unwrap_err();
        assert!(error.to_string().contains("reader panicked: broken"));
    }

    #[test]
    fn an_error_message_with_a_nul_is_reported_without_it() {
        let batches = std::iter::once(Err(ArrowError::ExternalError("bad\0 text".into())));
        let error = import("a", Box::new(batches)).unwrap().next();
        let error = error.unwrap().unwrap_err();
        assert!(error.to_string().contains("bad text"));
    }
}
