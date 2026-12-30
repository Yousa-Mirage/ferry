#![no_main]

use ferry_core::ReadStatFormat;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| ferry_fuzz::read(data, ReadStatFormat::SasXpt));
