# What haven reads, in the shape in which ferry gives it.

# haven's reader for `path`'s format.
haven_reader <- function(path) {
  switch(
    tolower(tools::file_ext(path)),
    dta = haven::read_dta,
    sas7bdat = haven::read_sas,
    xpt = haven::read_xpt,
    sav = haven::read_sav,
    zsav = haven::read_sav,
    por = haven::read_por,
    stop("no haven reader for ", path, call. = FALSE)
  )
}

# Read `path` with haven and strip what ferry doesn't return: the dataset's
# label and notes, and the display formats and widths. Labelled values become
# their codes, or with `value_labels = TRUE` their labels as by
# haven::as_factor(), unless only missing values have some: haven doesn't look
# at which do, and gives text then, too. With `user_na = TRUE`, SPSS user-defined missing values
# are kept; `catalog_file` gives a SAS file's value labels and `encoding` the
# encoding of a file's text.
read_haven <- function(
  path,
  value_labels = FALSE,
  empty_as_na = TRUE,
  user_na = FALSE,
  catalog_file = NULL,
  encoding = NULL
) {
  args <- list(path)
  if (user_na) {
    args$user_na <- TRUE
  }
  args$catalog_file <- catalog_file
  args$encoding <- encoding
  df <- do.call(haven_reader(path), args)
  if (value_labels) {
    # Only columns with labels: haven also makes a column with SPSS missing
    # values but no labels "labelled".
    keep <- vapply(
      haven_only_missing_labelled(path, df, user_na),
      isTRUE,
      logical(1)
    )
    df[!keep] <- lapply(df[!keep], function(col) {
      if (is.null(attr(col, "labels", exact = TRUE))) {
        col
      } else {
        structure(
          as.character(haven::as_factor(col)),
          label = attr(col, "label", exact = TRUE)
        )
      }
    })
  }
  df <- df |>
    haven::zap_labels(user_na = user_na) |>
    haven::zap_meta()

  if (empty_as_na) {
    df[] <- lapply(df, function(col) {
      if (is.character(col)) {
        col[!nzchar(col, keepNA = TRUE) & !is.na(col)] <- NA
      }
      col
    })
  }

  attr(df, "notes") <- NULL
  attr(df, "label") <- NULL
  as.data.frame(df)
}

# For each column of `df`, which haven read from `path`, whether it has numbers
# of which only missing values have labels: Stata's and SAS's special ones, or,
# unless `user_na`, those that the variable defines in an SPSS file.
haven_only_missing_labelled <- function(path, df, user_na = FALSE) {
  # haven only tells them if it keeps these values.
  spss <- tolower(tools::file_ext(path)) %in% c("sav", "zsav", "por")
  defined <- if (spss && !user_na) {
    haven_reader(path)(path, user_na = TRUE, n_max = 0)
  }
  lapply(stats::setNames(nm = names(df)), function(name) {
    labels <- attr(df[[name]], "labels", exact = TRUE)
    if (!is.numeric(labels) || length(labels) == 0) {
      return(FALSE)
    }
    range <- attr(defined[[name]], "na_range") %||% c(Inf, -Inf)
    all(
      is.na(labels) |
        labels %in% attr(defined[[name]], "na_values") |
        (labels >= range[[1]] & labels <= range[[2]])
    )
  })
}

# Display format of column `col` of a data frame haven read, or NA.
haven_format <- function(col) {
  haven::meta(col)@format %||% NA_character_
}

# Fixture files (paths relative to the fixtures directory) with an extension
# in `extensions`, less those haven can't read.
haven_fixtures <- function(
  extensions = c("dta", "sas7bdat", "sav", "zsav", "xpt", "por")
) {
  files <- list.files(
    fixture(),
    pattern = paste0("[.](", paste(extensions, collapse = "|"), ")$"),
    recursive = TRUE
  )
  setdiff(files, haven_cannot_read)
}

# The variables of `path` as haven reports them (`...` goes to its reader), in
# the shape of read_metadata()'s `variables` without its row names:
# name, label, display format, type, and haven's SPSS display settings.
haven_variables <- function(path, ...) {
  df <- haven_reader(path)(path, n_max = 0, ...)
  column_text <- function(f) {
    vapply(df, function(col) f(col) %||% NA_character_, character(1))
  }
  # `get()` of haven's SPSS metadata (meta_var_spss), or NULL for other
  # formats.
  spss_meta <- function(col, get) {
    meta <- haven::meta(col)
    if (inherits(meta, "haven::meta_var_spss")) get(meta)
  }
  is_string <- vapply(df, is.character, logical(1))

  out <- data.frame(
    name = names(df),
    label = column_text(function(col) attr(col, "label", exact = TRUE)),
    format = vapply(df, haven_format, character(1)),
    type = ifelse(is_string, "character", "numeric"),
    measure = column_text(function(col) spss_meta(col, \(meta) meta@measure)),
    display_width = vapply(
      df,
      function(col) {
        as.integer(spss_meta(col, \(meta) meta@display_width) %||% NA)
      },
      integer(1)
    ),
    alignment = column_text(function(col) {
      spss_meta(col, \(meta) meta@alignment)
    })
  )
  rownames(out) <- NULL
  out
}

# Attribute `which` ("labels", "na_values" or "na_range") of each column haven
# reads from `path`, as a list named by column, without the columns that don't
# have it: the shape of read_metadata()'s list of the same name.
haven_attribute <- function(path, which, ...) {
  df <- haven_reader(path)(path, n_max = 0, ...)
  attrs <- lapply(df, attr, which, exact = TRUE)
  attrs[!vapply(attrs, is.null, logical(1))]
}

# haven's value labels of `path` (`...` goes to its reader), split as
# read_metadata() splits them: `values`, the labels of values (numbers
# as doubles), and `missing`, the codes of the labelled Stata and SAS missing
# values haven puts on NAs: "." for a plain NA, else "." and the NA's tag (in
# upper case for SAS, as SAS writes them).
haven_labels <- function(path, ...) {
  sas <- tolower(tools::file_ext(path)) %in% c("sas7bdat", "xpt")
  parts <- lapply(haven_attribute(path, "labels", ...), function(labels) {
    if (!is.numeric(labels)) {
      return(list(values = labels))
    }
    labels <- stats::setNames(as.double(labels), names(labels))
    tags <- haven::na_tag(labels)
    if (sas) {
      tags <- toupper(tags)
    }
    codes <- stats::setNames(
      ifelse(is.na(tags), ".", paste0(".", tags)),
      names(labels)
    )
    missing <- is.na(labels)
    list(
      values = if (!all(missing)) labels[!missing],
      missing = if (any(missing)) codes[missing]
    )
  })
  part <- function(name) {
    out <- lapply(parts, `[[`, name)
    out[!vapply(out, is.null, logical(1))]
  }
  list(values = part("values"), missing = part("missing"))
}

haven_value_labels <- function(path, ...) {
  haven_labels(path, ...)$values
}

haven_missing_labels <- function(path, ...) {
  haven_labels(path, ...)$missing
}

# The code of each missing value haven keeps when it reads `path`, as
# read_data(missing_codes = TRUE) reports them: a list of character vectors
# named by column, one for each column that can have them. In Stata and SAS
# files, that is every numeric column, and the codes are the tags of its tagged
# NAs (".a", in upper case for SAS, as SAS writes them). In SPSS files, it is
# every column with user-defined missing values, and the codes are those
# values as text.
haven_missing_codes <- function(path) {
  ext <- tolower(tools::file_ext(path))
  if (ext %in% c("sav", "zsav")) {
    df <- haven::read_sav(path, user_na = TRUE)
    declared <- function(col) {
      !is.null(attr(col, "na_values")) || !is.null(attr(col, "na_range"))
    }
    return(lapply(Filter(declared, df), function(col) {
      value <- as.vector(haven::zap_labels(col, user_na = TRUE))
      ifelse(is.na(col) & !is.na(value), as.character(value), NA_character_)
    }))
  }
  df <- haven_reader(path)(path)
  lapply(Filter(Negate(is.character), df), function(col) {
    tags <- if (is.double(col)) haven::na_tag(col) else NA_character_
    if (ext == "sas7bdat") {
      tags <- toupper(tags)
    }
    rep_len(ifelse(is.na(tags), NA_character_, paste0(".", tags)), length(col))
  })
}

# `df` with each element of `codes` (as from haven_missing_codes()) added as a
# column `<name>_missing` right after column `name`.
add_missing_codes <- function(df, codes) {
  columns <- lapply(names(df), function(name) {
    column <- df[name]
    if (name %in% names(codes)) {
      column[[paste0(name, "_missing")]] <- codes[[name]]
    }
    column
  })
  do.call(cbind, columns)
}

# Old Stata files haven can't parse, each with a newer version of the same file
# that haven reads.
stata_twins <- c(
  "stata1_102" = "stata1_104",
  "stata1_103" = "stata1_104",
  "stata4_102" = "stata4_104",
  "stata4_103" = "stata4_104",
  "stata8_102" = "stata8_104",
  "stata8_103" = "stata8_104",
  "stata-compat-102" = "stata-compat-104",
  "stata-compat-103" = "stata-compat-104",
  "stata-compat-be-103" = "stata-compat-be-104",
  "stata_int_validranges_102" = "stata_int_validranges_104",
  "stata_int_validranges_103" = "stata_int_validranges_104"
)

# Files haven can't read at all. Each has its own test in test-sas.R or
# test-stata.R.
haven_cannot_read <- c(
  file.path("stata", paste0(names(stata_twins), ".dta")),
  "sas/data_pandas/zero_variables.sas7bdat"
)

# Files that differ from haven on purpose. Each difference is pinned by its own
# test in test-sas.R or test-stata.R, which also checks the file's other
# columns against haven.
differs_from_haven <- c(
  "stata/stata13_dates.dta",
  "stata/stata2_113.dta",
  "stata/stata2_114.dta",
  "stata/stata2_115.dta",
  "stata/stata2_117.dta",
  "stata/stata9_115.dta",
  "stata/stata9_117.dta",
  "stata/stata1_encoding_118.dta"
)
