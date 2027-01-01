//! What the fuzz targets do with the bytes they get: read them as a file, which
//! must give data or an error. A panic, too much memory or time, and data that
//! breaks what the readers promise are bugs.

use arrow_array::{Array, RecordBatch};
use ferry_core::{
    MissingCodeOptions, ReadResult, ReadSeek, ReadSource, ReadStatFormat, ScanOptions,
    TextEncoding, readstat_batches, readstat_metadata,
};
use std::io::Cursor;
use std::sync::Arc;

/// A SAS file whose columns have formats of a catalog.
const SAS_FILE: &[u8] = include_bytes!("../../tests/testthat/files/haven/sas/tagged-na.sas7bdat");

struct Bytes(Arc<[u8]>);

impl ReadSource for Bytes {
    fn open_reader(&self) -> std::io::Result<Box<dyn ReadSeek>> {
        Ok(Box::new(Cursor::new(Arc::clone(&self.0))))
    }

    fn byte_len(&self) -> std::io::Result<u64> {
        Ok(self.0.len() as u64)
    }
}

/// Read `data` as a file of `format`.
pub fn read(data: &[u8], format: ReadStatFormat) {
    let source: Arc<dyn ReadSource> = Arc::new(Bytes(data.into()));
    read_with(&source, format, None);
}

/// Read a SAS file with `data` as its catalog.
pub fn read_catalog(data: &[u8]) {
    let source: Arc<dyn ReadSource> = Arc::new(Bytes(SAS_FILE.into()));
    let catalog = Arc::new(Bytes(data.into()));
    read_with(&source, ReadStatFormat::Sas, Some(catalog));
}

fn read_with(
    source: &Arc<dyn ReadSource>,
    format: ReadStatFormat,
    sas_catalog: Option<Arc<dyn ReadSource>>,
) {
    let labels = ScanOptions {
        threads: Some(1),
        sas_catalog,
        ..ScanOptions::default()
    };
    let rows = readstat_metadata(Arc::clone(source), format, &labels)
        .ok()
        .and_then(|metadata| metadata.row_count)
        .unwrap_or(0);
    // Small batches, but not too many: a damaged file can record many rows. No
    // larger than the default ones either, as memory is allocated for them.
    let batch_rows = (rows as usize / 1000).clamp(3, 100_000);
    check_read(source, format, &labels, batch_rows);

    let codes = ScanOptions {
        // So far into the file that rows before it can take several jobs.
        offset: (rows as usize / 2).max(1),
        missing_string_as_null: false,
        value_labels_as_strings: false,
        convert_dates: false,
        // Instead of the one the file says: one in which bytes can be missing.
        text_encoding: TextEncoding::for_label("GBK"),
        missing_codes: Some(MissingCodeOptions {
            columns: None,
            suffix: "_missing".to_string(),
        }),
        ..labels
    };
    check_read(source, format, &codes, batch_rows);
}

/// Read `source` in the batches it has by default, and in small ones of
/// `batch_rows` rows on two threads, which must give the same.
fn check_read(
    source: &Arc<dyn ReadSource>,
    format: ReadStatFormat,
    options: &ScanOptions,
    batch_rows: usize,
) {
    let small = ScanOptions {
        threads: Some(2),
        chunk_size: Some(batch_rows),
        ..options.clone()
    };
    match (
        batches(source, format, options),
        batches(source, format, &small),
    ) {
        (Ok(expected), Ok(batches)) => assert_same_rows(&expected, &batches),
        (Err(_), Err(_)) => {}
        (Ok(_), Err(e)) => panic!("only small batches are an error: {e}"),
        (Err(e), Ok(_)) => panic!("only large batches are an error: {e}"),
    }
}

/// The batches of a read, which must have the schema and the number of rows
/// that the reader said.
fn batches(
    source: &Arc<dyn ReadSource>,
    format: ReadStatFormat,
    options: &ScanOptions,
) -> ReadResult<Vec<RecordBatch>> {
    let reader = readstat_batches(Arc::clone(source), format, options)?;
    let schema = reader.schema();
    let row_count = reader.row_count();
    let batches = reader.collect::<ReadResult<Vec<_>>>()?;
    for batch in &batches {
        assert_eq!(batch.schema(), schema);
    }
    if let Some(expected) = row_count {
        assert_eq!(n_rows(&batches), expected, "the number of rows");
    }
    Ok(batches)
}

fn n_rows(batches: &[RecordBatch]) -> usize {
    batches.iter().map(RecordBatch::num_rows).sum()
}

/// Whether `expected` and `batches`, which are split elsewhere, have the same rows.
fn assert_same_rows(expected: &[RecordBatch], batches: &[RecordBatch]) {
    assert_eq!(n_rows(expected), n_rows(batches), "the number of rows");
    let mut batches = batches.iter().filter(|batch| batch.num_rows() > 0);
    let mut rest: Option<RecordBatch> = None;
    for batch in expected {
        let mut start = 0;
        while start < batch.num_rows() {
            let Some(part) = rest.take().or_else(|| batches.next().cloned()) else {
                unreachable!("both have the same number of rows");
            };
            let rows = part.num_rows().min(batch.num_rows() - start);
            let columns = batch.columns().iter().zip(part.columns());
            for (i, (a, b)) in columns.enumerate() {
                assert_eq!(
                    a.slice(start, rows).to_data(),
                    b.slice(0, rows).to_data(),
                    "column {i}"
                );
            }
            if rows < part.num_rows() {
                rest = Some(part.slice(rows, part.num_rows() - rows));
            }
            start += rows;
        }
    }
}
