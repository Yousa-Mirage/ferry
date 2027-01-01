# Text in the encodings that files can be in is the text haven reads, which
# has iconv decode it.

# Texts in `encoding`, one of iconv's, as raw vectors: `text`, or each byte that
# is a character in it, but for NUL.
texts_in <- function(encoding, text = NULL) {
  if (!is.null(text)) {
    return(iconv(text, "UTF-8", encoding, toRaw = TRUE))
  }
  bytes <- lapply(0x01:0xff, \(byte) as.raw(c(0x61, byte, 0x62)))
  bytes[!is.na(iconv(bytes, encoding, "UTF-8"))]
}

# The path of a file of type `ext`, removed after the test, with a column `x`
# of these `texts`, raw vectors. It says that they are UTF-8, but for a Stata or
# SAS transport file ("dta", "xpt"), which don't say.
local_encoded <- function(texts, ext, env = parent.frame()) {
  width <- max(lengths(texts), 4L)
  placeholder <- strrep("Q", width)
  df <- data.frame(x = rep(placeholder, length(texts)))
  path <- withr::local_tempfile(fileext = paste0(".", ext), .local_envir = env)
  switch(
    ext,
    sav = haven::write_sav(df, path, compress = "none"),
    sas7bdat = suppressWarnings(haven::write_sas(df, path)),
    xpt = haven::write_xpt(df, path),
    dta = haven::write_dta(df, path, version = 13)
  )
  bytes <- readBin(path, "raw", file.size(path))
  starts <- grepRaw(placeholder, bytes, fixed = TRUE, all = TRUE)
  stopifnot(length(starts) == length(texts))
  for (i in seq_along(texts)) {
    pad <- if (ext == "dta") as.raw(0) else charToRaw(" ")
    padding <- rep(pad, width - length(texts[[i]]))
    bytes[starts[[i]] + seq_len(width) - 1L] <- c(texts[[i]], padding)
  }
  writeBin(bytes, path)
  path
}

# Expect that ferry reads the file at `path`, whose text is in `encoding`, like
# haven does. Other arguments, such as `encoding`, are for both.
expect_read_like_haven <- function(path, label, ...) {
  expect_equal_data(read_codes(path, ...), read_haven(path, ...), label = label)
}

# ReadStat's names, which it gives to iconv, of the encodings with a byte for
# each character, by their codes in SAS files. Not all systems have an iconv with
# all of them. That of macOS gives haven wrong text in Windows-1258 (code 68).
sas_single_byte <- c(
  "29" = "ISO-8859-1",
  "30" = "ISO-8859-2",
  "31" = "ISO-8859-3",
  "32" = "ISO-8859-4",
  "33" = "ISO-8859-5",
  "34" = "ISO-8859-6",
  "35" = "ISO-8859-7",
  "36" = "ISO-8859-8",
  "37" = "ISO-8859-9",
  "38" = "ISO-8859-10",
  "39" = "ISO-8859-11",
  "40" = "ISO-8859-15",
  "41" = "CP437",
  "42" = "CP850",
  "43" = "CP852",
  "44" = "CP857",
  "45" = "CP858",
  "46" = "CP862",
  "47" = "CP864",
  "48" = "CP865",
  "49" = "CP866",
  "50" = "CP869",
  "51" = "CP874",
  "56" = "CP737",
  "57" = "CP775",
  "58" = "CP860",
  "59" = "CP863",
  "60" = "CP1250",
  "61" = "CP1251",
  "62" = "CP1252",
  "63" = "CP1253",
  "64" = "CP1254",
  "65" = "CP1255",
  "66" = "CP1256",
  "67" = "CP1257",
  "69" = "MACROMAN",
  "227" = "ISO-8859-14",
  "242" = "ISO-8859-13"
)

# The same by the numbers of code pages in SPSS files, which has others too.
spss_single_byte <- c(
  "2" = "CP1252",
  "3" = "CP1252",
  "437" = "CP437",
  "708" = "ASMO-708",
  "737" = "CP737",
  "775" = "CP775",
  "850" = "CP850",
  "852" = "CP852",
  "855" = "CP855",
  "857" = "CP857",
  "858" = "CP858",
  "860" = "CP860",
  "861" = "CP861",
  "862" = "CP862",
  "863" = "CP863",
  "864" = "CP864",
  "865" = "CP865",
  "866" = "CP866",
  "869" = "CP869",
  "874" = "CP874",
  "1250" = "CP1250",
  "1251" = "CP1251",
  "1252" = "CP1252",
  "1253" = "CP1253",
  "1254" = "CP1254",
  "1255" = "CP1255",
  "1256" = "CP1256",
  "1257" = "CP1257",
  "10000" = "MACROMAN",
  "20127" = "US-ASCII",
  "20866" = "KOI8-R",
  "28591" = "ISO-8859-1",
  "28592" = "ISO-8859-2",
  "28593" = "ISO-8859-3",
  "28594" = "ISO-8859-4",
  "28595" = "ISO-8859-5",
  "28596" = "ISO-8859-6",
  "28597" = "ISO-8859-7",
  "28598" = "ISO-8859-8",
  "28599" = "ISO-8859-9",
  "28603" = "ISO-8859-13",
  "28605" = "ISO-8859-15"
)

# Letters that only some of the encodings of a Mac have, by iconv's names. The
# rest of these encodings changed with the versions of the Mac.
mac_letters <- c(
  MACGREEK = "\u0391\u03a8\u03b1\u03c8",
  MACTURKISH = "\u011e\u011f\u0130\u015e\u015f",
  MACICELAND = "\u00dd\u00fd\u00de\u00fe\u00d0\u00f0",
  MACCROATIAN = "\u0160\u017d\u0106\u010c\u0111",
  MACROMANIA = "\u0102\u0103",
  MACCENTRALEUROPE = "\u0104\u0141\u0142\u0150\u0171"
)

# Text of languages that need more than one byte for a character.
japanese <- c("\u65e5\u672c\u8a9e", "\u3042\u30a2", "a\u6f22b")
korean <- c("\ud55c\uad6d\uc5b4", "a\uac00b")
simplified <- c("\u4e2d\u6587\u5b57", "a\u5317b")
traditional <- c("\u4e2d\u6587\u5b57", "a\u81fab")

# Those of `encodings` that this system's iconv, and so haven, has. Skips the
# test if there are none, and on Windows, whose own tables give other characters
# than Unicode's for some bytes, and control characters for undefined ones.
known_to_iconv <- function(encodings) {
  skip_on_os("windows")
  known <- encodings[encodings %in% toupper(iconvlist())]
  skip_if(length(known) == 0L, "iconv has none of the encodings")
  known
}

test_that("every byte of a SAS file's single-byte encoding is read like haven", {
  encodings <- known_to_iconv(sas_single_byte)
  for (code in names(encodings)) {
    path <- local_encoded(texts_in(encodings[[code]]), "sas7bdat")
    set_sas_encoding(path, as.integer(code))

    expect_read_like_haven(path, encodings[[code]])
  }
})

test_that("SAS files in Windows-1258 are read", {
  # By the table of the code page, as systems' iconv differ: some join letters
  # with the accents after them.
  texts <- list(
    as.raw(c(0xd0, 0xfd, 0xf5, 0x6e, 0x67)),
    as.raw(c(0x56, 0x69, 0xea, 0xf2, 0x74)),
    as.raw(c(0x35, 0x20, 0xfe))
  )
  path <- local_encoded(texts, "sas7bdat")
  set_sas_encoding(path, 68)

  expect_equal_data(
    read_codes(path),
    data.frame(x = c("\u0110\u01b0\u01a1ng", "Vi\u00ea\u0323t", "5 \u20ab"))
  )
})

test_that("SAS files in the encodings of East Asia are read like haven", {
  files <- list(
    list(code = 118, encoding = "CP950", text = traditional),
    list(code = 123, encoding = "BIG5", text = traditional),
    list(code = 125, encoding = "GB18030", text = simplified),
    list(code = 126, encoding = "CP936", text = simplified),
    list(code = 134, encoding = "EUC-JP", text = japanese),
    list(code = 136, encoding = "CP932", text = japanese),
    list(code = 138, encoding = "CP932", text = japanese),
    list(code = 140, encoding = "EUC-KR", text = korean),
    list(code = 141, encoding = "CP949", text = korean),
    list(code = 142, encoding = "CP949", text = korean),
    list(code = 205, encoding = "GB18030", text = simplified)
  )
  for (file in files) {
    path <- local_encoded(texts_in(file$encoding, file$text), "sas7bdat")
    set_sas_encoding(path, file$code)

    expect_read_like_haven(path, file$encoding)
    expect_equal_data(read_codes(path), data.frame(x = file$text))
  }
})

test_that("a SAS file in ISO-2022-JP, whose bytes are all ASCII, is read like haven", {
  # Texts end in ASCII, as haven reads each as if it followed the one before.
  texts <- texts_in("ISO-2022-JP", paste0(japanese, "."))
  path <- local_encoded(texts, "sas7bdat")
  set_sas_encoding(path, 167)

  expect_equal_data(read_codes(path), read_haven(path))
  expect_equal_data(read_codes(path), data.frame(x = paste0(japanese, ".")))
})

test_that("every byte of an SPSS file's single-byte code page is read like haven", {
  encodings <- known_to_iconv(spss_single_byte)
  for (code_page in names(encodings)) {
    path <- local_encoded(texts_in(encodings[[code_page]]), "sav")
    set_sav_code_page(path, as.integer(code_page))

    expect_read_like_haven(path, encodings[[code_page]])
  }
})

test_that("SPSS files in the code pages of East Asia are read like haven", {
  files <- list(
    list(code_page = 4, encoding = "CP932", text = japanese),
    list(code_page = 932, encoding = "CP932", text = japanese),
    list(code_page = 936, encoding = "CP936", text = simplified),
    list(code_page = 949, encoding = "CP949", text = korean),
    list(code_page = 950, encoding = "BIG5", text = traditional),
    list(code_page = 20932, encoding = "EUC-JP", text = japanese),
    list(code_page = 51932, encoding = "EUC-JP", text = japanese),
    list(code_page = 51936, encoding = "GBK", text = simplified),
    list(code_page = 51949, encoding = "EUC-KR", text = korean),
    list(code_page = 54936, encoding = "GB18030", text = simplified)
  )
  for (file in files) {
    path <- local_encoded(texts_in(file$encoding, file$text), "sav")
    set_sav_code_page(path, file$code_page)

    expect_read_like_haven(path, file$encoding)
    expect_equal_data(read_codes(path), data.frame(x = file$text))
  }
})

test_that("every byte of SPSS files that name an ISO encoding is read like haven", {
  encodings <- known_to_iconv(c(
    "ISO-8859-1",
    "ISO8859-1",
    "ISO_8859-1",
    "LATIN1",
    "ISO-8859-9",
    "ISO8859-9",
    "ISO_8859-9",
    "LATIN5",
    "ISO-8859-11",
    "ISO8859-11"
  ))
  for (encoding in encodings) {
    path <- local_encoded(texts_in(encoding), "sav")
    set_sav_encoding(path, encoding)

    expect_read_like_haven(path, encoding)
  }
})

test_that("SPSS files that name their encoding as a code page are read like haven", {
  files <- list(
    list(name = "cp850", encoding = "CP850", text = "D\u00fcsseldorf"),
    list(name = "IBM850", encoding = "CP850", text = "D\u00fcsseldorf"),
    list(name = "windows-936", encoding = "CP936", text = simplified),
    list(name = "cp936", encoding = "CP936", text = simplified),
    list(name = "cp949", encoding = "CP949", text = korean),
    list(name = "cp932", encoding = "CP932", text = japanese)
  )
  for (file in files) {
    path <- local_encoded(texts_in(file$encoding, file$text), "sav")
    set_sav_encoding(path, file$name)

    expect_read_like_haven(path, file$name)
    expect_equal_data(read_codes(path), data.frame(x = file$text))
  }
})

test_that("every byte of each single-byte encoding that `encoding` names is read like haven", {
  encodings <- known_to_iconv(c(
    unique(c(sas_single_byte, spss_single_byte)),
    "LATIN1",
    "L1",
    "CP819",
    "ISO8859-1",
    "ISO_8859-1",
    "LATIN2",
    "LATIN5",
    "ISO8859-9"
  ))
  for (encoding in encodings) {
    path <- local_encoded(texts_in(encoding), "dta")

    expect_read_like_haven(path, encoding, encoding = encoding)
  }
})

test_that("`encoding` goes before the one that a file records, like in haven", {
  texts <- list(
    "ISO-8859-1" = NULL,
    "CP1252" = NULL,
    "CP850" = NULL,
    "GBK" = simplified,
    "CP932" = japanese
  )
  for (encoding in names(texts)) {
    for (ext in c("sas7bdat", "sav")) {
      path <- local_encoded(texts_in(encoding, texts[[encoding]]), ext)

      expect_read_like_haven(path, encoding, encoding = encoding)
    }
  }
})

test_that("compressed SPSS files are read in `encoding`, like in haven", {
  text <- c("\u5317\u4eac", "caf\u00e9", "text", strrep("\u6771\u4eac", 50))
  df <- data.frame(x = text, number = 1:4 + 0)
  for (compress in c("byte", "zsav")) {
    path <- withr::local_tempfile(fileext = ".sav")
    haven::write_sav(df, path, compress = compress)
    # A name as long as "UTF-8", which its text is in: a .zsav file records the
    # places of its blocks.
    set_sav_encoding(path, "CP850")

    expect_read_like_haven(path, compress, encoding = "UTF-8")
    expect_equal_data(read_codes(path, encoding = "UTF-8"), df)
  }
})

test_that("SAS transport files are read in `encoding`", {
  # haven takes their text for UTF-8.
  texts <- list(
    "CP1252" = c("caf\u00e9", "5 \u20ac"),
    "GBK" = simplified,
    "CP932" = japanese
  )
  for (encoding in names(texts)) {
    path <- local_encoded(texts_in(encoding, texts[[encoding]]), "xpt")

    expect_equal_data(
      read_codes(path, encoding = encoding),
      data.frame(x = texts[[encoding]]),
      label = encoding
    )
  }
})

test_that("every byte can be got back from text read as latin1", {
  # Also those that no UTF-8 has, and characters that are cut off. Not NUL, which
  # ends a text.
  texts <- c(
    lapply(1:255, \(byte) as.raw(c(0x61, byte, 0x62))),
    list(as.raw(c(0x68, 0xc3)), as.raw(c(0x61, 0xe4, 0xb8)))
  )
  for (ext in c("sas7bdat", "xpt", "sav", "dta")) {
    path <- local_encoded(texts, ext)
    x <- read_codes(path, encoding = "latin1")$x

    expect_identical(iconv(x, "UTF-8", "latin1", toRaw = TRUE), texts)
    expect_identical(iconv(x, "UTF-8", "ISO-8859-1", toRaw = TRUE), texts)
  }
})

test_that("names and labels of SAS files are read in `encoding`", {
  text <- "\u00e4\u00f6\u00fc\u00df"
  df <- data.frame(QRST = with_label("QRST", "QRST"))
  paths <- c(
    suppressWarnings(local_written(df, "sas7bdat")),
    local_written(df, "xpt", version = 5, name = "data"),
    local_written(df, "xpt", version = 8, name = "data")
  )
  for (path in paths) {
    patch_file(path, "QRST", texts_in("CP1252", text)[[1]])

    meta <- read_metadata(path, encoding = "windows-1252")

    expect_equal_data(
      read_codes(path, encoding = "windows-1252"),
      setNames(data.frame(with_label(text, text)), text)
    )
    expect_identical(meta$variables$name, text)
    expect_identical(meta$variables$label, text)
    expect_identical(meta$encoding, "windows-1252")
  }
})

test_that("the label of a SAS transport file is read in `encoding`", {
  path <- local_written(
    data.frame(x = 1),
    "xpt",
    name = "data",
    label = "QQQQ"
  )
  patch_file(path, "QQQQ", charToRaw("caf\xe9"))

  expect_identical(read_metadata(path, encoding = "latin1")$label, "caf\u00e9")
})

test_that("the long labels of a SAS transport file are read in `encoding`", {
  # Labels of more than 40 characters are in a record of their own, of another
  # kind (LABELV9, not LABELV8) if there are formats of more than 8 characters.
  label <- strrep("l", 60)
  for (format in c("BEST", "LONGFORMATNAME")) {
    path <- withr::local_tempfile(fileext = ".xpt")
    x <- with_label(1, paste0(label, "QQQQ"))
    attr(x, "format.sas") <- format
    haven::write_xpt(data.frame(x = x), path, version = 8, name = "data")
    record <- if (format == "BEST") "LABELV8" else "LABELV9"
    expect_length(grepRaw(record, readBin(path, "raw", 1e5), fixed = TRUE), 1)
    patch_file(path, "QQQQ", charToRaw("caf\xe9"))

    variables <- read_metadata(path, encoding = "latin1")$variables

    expect_identical(variables$label, paste0(label, "caf\u00e9"))
    expect_identical(variables$format, format)
  }
})

test_that("a column of a SAS file can be selected by its name in `encoding`", {
  path <- withr::local_tempfile(fileext = ".sas7bdat")
  suppressWarnings(haven::write_sas(data.frame(a = 1, QQQQ = 2), path))
  patch_file(path, "QQQQ", texts_in("CP1252", "\u00e4\u00f6\u00fc\u00df")[[1]])

  expect_equal_data(
    read_codes(
      path,
      encoding = "latin1",
      col_select = "\u00e4\u00f6\u00fc\u00df"
    ),
    data.frame("\u00e4\u00f6\u00fc\u00df" = 2, check.names = FALSE)
  )
})

test_that("an SPSS file that doesn't record its encoding is read in `encoding`, like in haven", {
  path <- withr::local_tempfile(fileext = ".sav")
  df <- data.frame(
    QRST = haven::labelled(c("QRST", "a"), c(QRST = "a"), "QRST")
  )
  haven::write_sav(df, path, compress = "none")
  patch_file(path, "QRST", gbk_bytes("\u5317\u4eac"))
  set_sav_encoding(path, NULL)

  expect_read_like_haven(path, "GBK", encoding = "GBK")
  expect_equal_data(
    read_sav(path, encoding = "GBK"),
    data.frame(
      "\u5317\u4eac" = with_label(rep("\u5317\u4eac", 2), "\u5317\u4eac"),
      check.names = FALSE
    )
  )
  expect_equal_data(
    read_metadata(path, encoding = "GBK")$variables,
    haven_variables(path, encoding = "GBK")
  )
  expect_identical(read_metadata(path, encoding = "GBK")$encoding, "GBK")
})

test_that("missing values and labels of SPSS strings are read in `encoding`, like in haven", {
  path <- withr::local_tempfile(fileext = ".sav")
  long <- strrep("z", 20)
  df <- data.frame(
    short = haven::labelled_spss(
      c("QRST", "b", "c"),
      labels = c(QRST = "b"),
      na_values = "QRST"
    ),
    long = haven::labelled(c("QRST", long, "b"), c(QRST = long, k = "QRST"))
  )
  haven::write_sav(df, path, compress = "none")
  patch_file(path, "QRST", charToRaw("caf\xe9"))

  expect_read_like_haven(path, "user_na = FALSE", encoding = "latin1")
  expect_read_like_haven(
    path,
    "user_na = TRUE",
    encoding = "latin1",
    user_na = TRUE
  )
  expect_equal(
    read_metadata(path, encoding = "latin1")$value_labels,
    haven_value_labels(path, encoding = "latin1")
  )
  expect_equal_data(
    read_sav(path, encoding = "latin1", missing_codes = TRUE),
    data.frame(
      short = c(NA, "caf\u00e9", "c"),
      short_missing = c("caf\u00e9", NA, NA),
      long = c("k", "caf\u00e9", "b")
    )
  )
})

test_that("a SAS catalog is read in `encoding` if it doesn't record its own", {
  labels <- function(catalog) {
    names(
      read_sas_metadata(
        test_file("haven/sas/utf8-catalog.sas7bdat"),
        catalog_file = catalog,
        encoding = "latin1"
      )$missing_labels$x
    )
  }
  silent <- test_file("haven/sas/utf8-catalog.sas7bcat")
  says_utf8 <- withr::local_tempfile(fileext = ".sas7bcat")
  file.copy(silent, says_utf8)
  set_sas_encoding(says_utf8, 20)

  # The bytes of "\u00c1ple" in UTF-8, each as a character.
  expect_equal(labels(silent), c("\u00c3\u0081ple", "Zebra"))
  expect_equal(labels(says_utf8), c("\u00c1ple", "Zebra"))
})

test_that("the encoding in the metadata of a SAS file is a name for `encoding`", {
  path <- local_written(data.frame(x = "a"), "sas7bdat")
  # US-ASCII, EUC-JP, CP936 and Mac Roman.
  codes <- c("windows-1252" = 28, "EUC-JP" = 134, GBK = 126, macintosh = 69)
  for (name in names(codes)) {
    set_sas_encoding(path, codes[[name]])

    expect_identical(read_metadata(path)$encoding, name)
    expect_identical(read_metadata(path, encoding = name)$encoding, name)
  }
})

test_that("there is no warning about the encoding that a file records if `encoding` is given", {
  sas <- local_encoded(texts_in("CP1252", "caf\u00e9"), "sas7bdat")
  set_sas_encoding(sas, 99)
  sav <- local_encoded(texts_in("CP1252", "caf\u00e9"), "sav")
  set_sav_encoding(sav, "MACTHAI")

  for (path in c(sas, sav)) {
    expect_no_warning(df <- read_codes(path, encoding = "windows-1252"))
    expect_equal_data(df, data.frame(x = "caf\u00e9"))
  }
})

test_that("`encoding` can be each of those in the article", {
  articles <- file.path(
    test_path("../.."),
    c("vignettes/articles/details.qmd", "zh/articles/details.qmd")
  )
  skip_if_not(
    all(file.exists(articles)),
    "the articles are only in the source tree"
  )
  listed <- lapply(articles, function(article) {
    lines <- readLines(article, encoding = "UTF-8")
    start <- grep("\\| `encoding` \\|$", lines)
    end <- start + match("", lines[-seq_len(start)])
    rows <- lines[start:end]
    unlist(regmatches(rows, gregexpr('(?<=`")[^"]+', rows, perl = TRUE)))
  })
  expect_gt(length(listed[[1]]), 50)
  expect_identical(listed[[1]], listed[[2]])

  path <- local_encoded(list(charToRaw("text")), "dta")
  for (encoding in listed[[1]]) {
    expect_equal_data(
      read_codes(path, encoding = encoding),
      data.frame(x = "text"),
      label = encoding
    )
  }
})

test_that("the letters of KOI8-U are read like haven", {
  # Its other characters differ: in Windows and on the web, two are letters of
  # Belarusian.
  skip_if_not("KOI8-U" %in% toupper(iconvlist()))
  text <- "\u0404\u0406\u0407\u0490\u0454\u0456\u0457\u0491\u042f\u044f"
  path <- local_encoded(texts_in("KOI8-U", text), "dta")

  expect_read_like_haven(path, "KOI8-U", encoding = "KOI8-U")
  expect_equal_data(
    read_codes(path, encoding = "KOI8-U"),
    data.frame(x = text)
  )
})

test_that("the other names of ISO encodings don't mean those of Windows", {
  # Bytes that are other characters, or none, in the encodings of Windows.
  path <- local_encoded(list(as.raw(c(0x61, 0x80, 0x91))), "dta")
  for (name in c("CP28591", "CP28599", "ISO885911", "ISO_8859-11")) {
    expect_equal_data(
      read_codes(path, encoding = name),
      data.frame(x = "a\u0080\u0091"),
      label = name
    )
  }
})

# The byte that is "%" in ASCII is U+066A in Unicode's table of CP864. ferry has
# this table, so it reads the same on all systems. haven has the system's iconv
# decode text, and that of R on Windows takes the byte for "%", by Windows' table.
test_that("the percent sign of CP864 is the Arabic one on all systems", {
  path <- local_encoded(list(charToRaw("50%"), charToRaw("50")), "dta")

  expect_equal_data(
    read_codes(path, encoding = "CP864"),
    data.frame(x = c("50\u066a", "50"))
  )
})

test_that("haven reads the percent sign of CP864 as ferry does, except on Windows", {
  skip_if_not("CP864" %in% toupper(iconvlist()))
  path <- local_encoded(list(charToRaw("50%"), charToRaw("50")), "dta")
  on_windows <- .Platform$OS.type == "windows"

  expect_equal_data(
    read_haven(path, encoding = "CP864"),
    data.frame(x = c(if (on_windows) "50%" else "50\u066a", "50"))
  )
})

test_that("the formats of a Stata file, which start with %, are known in CP864", {
  path <- withr::local_tempfile(fileext = ".dta")
  df <- data.frame(date = as.Date("2024-02-29"), number = 1.5)
  haven::write_dta(df, path, version = 13)

  expect_equal_data(read_codes(path, encoding = "CP864"), df)
  expect_identical(
    read_metadata(path, encoding = "CP864")$variables$format,
    read_metadata(path)$variables$format
  )
})

test_that("`encoding` can name ISO-8859-15 as latin9", {
  path <- local_encoded(list(as.raw(c(0x35, 0x20, 0xa4))), "dta")

  expect_equal_data(
    read_codes(path, encoding = "latin9"),
    data.frame(x = "5 \u20ac")
  )
})

test_that("files in the encodings of a Mac are read like haven", {
  codes <- c(MACGREEK = 72, MACTURKISH = 75, MACICELAND = 163)
  codes <- c(codes, MACCROATIAN = 245, MACROMANIA = 247)
  for (encoding in known_to_iconv(names(mac_letters))) {
    texts <- texts_in(encoding, mac_letters[[encoding]])
    sav <- local_encoded(texts, "sav")
    set_sav_encoding(sav, encoding)

    expect_read_like_haven(sav, encoding)

    if (encoding %in% names(codes)) {
      sas <- local_encoded(texts, "sas7bdat")
      set_sas_encoding(sas, codes[[encoding]])

      expect_read_like_haven(sas, encoding)
    }
  }
})

test_that("names and labels in a DOS code page are read like haven", {
  path <- withr::local_tempfile(fileext = ".sav")
  df <- data.frame(QQQQ = haven::labelled(1:2, c(QQQQ = 1L), "QQQQ"))
  haven::write_sav(df, path)
  patch_file(path, "QQQQ", texts_in("CP850", "\u00e4\u00f6\u00fc\u00df")[[1]])
  set_sav_code_page(path, 850)

  expect_equal_data(read_codes(path), read_haven(path))
  expect_equal(
    read_sav(path, value_labels = TRUE)[[1]],
    with_label(c("\u00e4\u00f6\u00fc\u00df", "2"), "\u00e4\u00f6\u00fc\u00df")
  )
})

test_that("a UTF-8 character cut off at the end of a SAS or Stata string is dropped (haven keeps its bytes)", {
  cut_off <- as.raw(c(0x61, 0x62, 0x63, 0xe4, 0xb8))

  for (ext in c("sas7bdat", "xpt", "dta")) {
    path <- local_written(data.frame(text = c("abcde", "xyz")), ext)
    patch_file(path, "abcde", cut_off)

    expect_equal(charToRaw(read_haven(path)$text[[1]]), cut_off)
    expect_warning(
      df <- read_codes(path),
      class = "ferry_warning_cut_off_text"
    )
    expect_equal_data(df, data.frame(text = c("abc", "xyz")))
  }
})
