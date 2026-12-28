/// Magic number that identifies a SAS7BDAT file
pub const MAGIC_NUMBER: &[u8; 32] = &[
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc2, 0xea, 0x81, 0x60,
    0xb3, 0x14, 0x11, 0xcf, 0xbd, 0x92, 0x08, 0x00, 0x09, 0xc7, 0x31, 0x8c, 0x18, 0x1f, 0x10, 0x11,
];

/// Minimum header size
pub const HEADER_SIZE: usize = 288;

/// SAS epoch: 1960-01-01 (in days before Unix epoch 1970-01-01)
pub const SAS_EPOCH_OFFSET_DAYS: i32 = 3653;

/// Seconds per day for datetime conversion
pub const SECONDS_PER_DAY: i64 = 86400;

/// Compression signature for RLE (Run Length Encoding)
pub const COMPRESSION_SIGNATURE_RLE: &str = "SASYZCRL";

/// Compression signature for RDC (Ross Data Compression)
pub const COMPRESSION_SIGNATURE_RDC: &str = "SASYZCR2";

/// SAS's formats for datetimes, by name. Those of the `NL` families
/// (`NLDATMW`, …) are recognised by their prefix.
pub const DATETIME_FORMATS: &[&str] = &[
    "B8601DN", "B8601DT", "B8601DX", "B8601DZ", "B8601LX", "DATEAMPM", "DATETIME", "DTDATE",
    "DTMONYY", "DTWKDATX", "DTYEAR", "DTYYQC", "E8601DN", "E8601DT", "E8601DX", "E8601DZ",
    "E8601LX", "EURDFDT", "IS8601DN", "IS8601DT", "IS8601DZ", "MDYAMPM",
];

/// SAS's formats for dates, by name.
pub const DATE_FORMATS: &[&str] = &[
    "B8601DA", "DATE", "DAY", "DDMMYY", "DDMMYYB", "DDMMYYC", "DDMMYYD", "DDMMYYN", "DDMMYYP",
    "DDMMYYS", "DOWNAME", "E8601DA", "EURDFDD", "EURDFDE", "EURDFDN", "EURDFDWN", "EURDFMN",
    "EURDFMY", "EURDFWDX", "EURDFWKX", "HDATE", "HEBDATE", "IS8601DA", "JULDAY", "JULIAN",
    "MINGUO", "MMDDYY", "MMDDYYB", "MMDDYYC", "MMDDYYD", "MMDDYYN", "MMDDYYP", "MMDDYYS", "MMYY",
    "MMYYC", "MMYYD", "MMYYN", "MMYYP", "MMYYS", "MON", "MONNAME", "MONTH", "MONYY", "NENGO",
    "PDJULG", "PDJULI", "QTR", "QTRR", "WEEKDATE", "WEEKDATX", "WEEKDAY", "WEEKU", "WEEKV",
    "WEEKW", "WORDDATE", "WORDDATX", "YEAR", "YYMM", "YYMMC", "YYMMD", "YYMMDD", "YYMMDDB",
    "YYMMDDC", "YYMMDDD", "YYMMDDN", "YYMMDDP", "YYMMDDS", "YYMMN", "YYMMP", "YYMMS", "YYMON",
    "YYQ", "YYQC", "YYQD", "YYQN", "YYQP", "YYQR", "YYQRC", "YYQRD", "YYQRN", "YYQRP", "YYQRS",
    "YYQS", "YYQZ", "YYWEEKU", "YYWEEKV", "YYWEEKW",
];

/// SAS's formats for times, by name.
pub const TIME_FORMATS: &[&str] = &[
    "B8601LZ", "B8601TM", "B8601TX", "B8601TZ", "E8601LZ", "E8601TM", "E8601TX", "E8601TZ", "HHMM",
    "HOUR", "IS8601LZ", "IS8601TM", "IS8601TZ", "MMSS", "TIME", "TIMEAMPM", "TOD",
];
