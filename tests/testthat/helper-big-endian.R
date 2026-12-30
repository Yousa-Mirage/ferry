# Write the SPSS file at `path`, a `.sav` by haven, to `to` as a computer with
# the bytes of numbers in the opposite order (big-endian) does. haven can't
# write one, but read it.
write_big_endian_sav <- function(path, to) {
  file <- new.env()
  file$bytes <- readBin(path, "raw", file.size(path))
  # How many bytes are done, and these, as a list of raw vectors.
  file$at <- 0L
  file$out <- list()

  swap_header(file)
  is_text <- swap_dictionary(file)
  if (file$compressed) {
    swap_compressed_rows(file, is_text)
  } else {
    while (file$at < length(file$bytes)) {
      lapply(is_text, \(is_text) swap_cell(file, is_text))
    }
  }
  writeBin(unlist(file$out), to)
}

# The next `n` bytes of `file`, which are kept as they are.
keep_text <- function(file, n) {
  # `n` can be a number that is read from the file, before this.
  force(n)
  bytes <- file$bytes[file$at + seq_len(n)]
  file$at <- file$at + n
  file$out <- c(file$out, list(bytes))
  bytes
}

# The next `n` numbers of `size` bytes of `file`, as bytes: they are reversed.
swap_numbers <- function(file, n, size) {
  bytes <- keep_text(file, n * size)
  swapped <- matrix(bytes, nrow = size)[rev(seq_len(size)), ]
  file$out[[length(file$out)]] <- c(swapped)
  bytes
}

swap_doubles <- function(file, n = 1L) {
  swap_numbers(file, n, 8L)
}

swap_ints <- function(file, n = 1L) {
  force(n)
  bytes <- swap_numbers(file, n, 4L)
  readBin(bytes, "integer", n, size = 4L, endian = "little")
}

# The next 8 bytes of `file`, text or a number.
swap_cell <- function(file, is_text) {
  if (is_text) keep_text(file, 8L) else swap_doubles(file)
}

# `length`, with the padding to a multiple of `to`.
padded <- function(length, to) {
  (length + to - 1L) %/% to * to
}

swap_header <- function(file) {
  keep_text(file, 64L)
  numbers <- swap_ints(file, 5L)
  file$compressed <- numbers[[3L]] == 1L
  swap_doubles(file)
  keep_text(file, 84L)
}

# Swap the records before the rows. Returns whether each 8 bytes of a row are
# text.
swap_dictionary <- function(file) {
  is_text <- logical()
  repeat {
    type <- swap_ints(file)
    if (type == 2L) {
      is_text <- c(is_text, swap_variable(file))
    } else if (type == 3L) {
      swap_value_labels(file, is_text)
    } else if (type == 7L) {
      swap_extension(file)
    } else {
      stopifnot(type == 999L)
      swap_ints(file)
      return(is_text)
    }
  }
}

# Returns whether the variable is text.
swap_variable <- function(file) {
  # Its width, whether it has a label, its number of missing values, and its
  # formats.
  numbers <- swap_ints(file, 5L)
  is_text <- numbers[[1L]] != 0L
  keep_text(file, 8L)
  if (numbers[[2L]] == 1L) {
    keep_text(file, padded(swap_ints(file), 4L))
  }
  for (i in seq_len(abs(numbers[[3L]]))) {
    swap_cell(file, is_text)
  }
  is_text
}

swap_value_labels <- function(file, is_text) {
  n <- swap_ints(file)
  # The variables, which tell whether the values are text, come after them.
  end <- file$at
  for (i in seq_len(n)) {
    end <- end + 8L + padded(as.integer(file$bytes[[end + 9L]]) + 1L, 8L)
  }
  # After the type of their record and their number.
  variable <- readBin(file$bytes[end + 9:12], "integer", endian = "little")
  for (i in seq_len(n)) {
    swap_cell(file, is_text[[variable]])
    length <- as.integer(file$bytes[[file$at + 1L]])
    keep_text(file, padded(length + 1L, 8L))
  }
  swap_ints(file)
  swap_ints(file, swap_ints(file))
}

swap_extension <- function(file) {
  record <- swap_ints(file, 3L)
  size <- record[[2L]]
  n <- record[[3L]]
  end <- file$at + size * n
  switch(
    as.character(record[[1L]]),
    "3" = {
      swap_ints(file, n)
      # Its 7th number is the order of bytes: 1 for this one, 2 for haven's.
      file$out[[length(file$out)]][25:28] <- as.raw(c(0, 0, 0, 1))
    },
    "4" = ,
    "16" = swap_doubles(file, n),
    "11" = swap_ints(file, n),
    # The labels and missing values of long text.
    "21" = while (file$at < end) {
      keep_text(file, swap_ints(file))
      swap_ints(file)
      for (i in seq_len(2L * swap_ints(file))) {
        keep_text(file, swap_ints(file))
      }
    },
    "22" = while (file$at < end) {
      keep_text(file, swap_ints(file))
      n <- as.integer(keep_text(file, 1L))
      swap_ints(file)
      keep_text(file, 8L * n)
    },
    keep_text(file, size * n)
  )
}

# Each 8 bytes say what the next 8 cells are: 253 is one that follows them, 0
# and 252 are none, and the others are the cell.
swap_compressed_rows <- function(file, is_text) {
  cells <- 0L
  while (file$at < length(file$bytes)) {
    for (code in as.integer(keep_text(file, 8L))) {
      if (code == 253L) {
        swap_cell(file, is_text[[cells %% length(is_text) + 1L]])
      }
      cells <- cells + !code %in% c(0L, 252L)
    }
  }
}
