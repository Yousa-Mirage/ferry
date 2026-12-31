# Count the lines of a Cobertura report, covr's, that an LCOV report has as run as
# run, too: those the Rust tests run.
#
# Usage, from the package root: Rscript add-rust-coverage.R <cobertura> <lcov>

args <- commandArgs(trailingOnly = TRUE)
report <- xml2::read_xml(args[[1]])
lcov <- readLines(args[[2]])

# "SF:<path>" begins the lines of a file, each "DA:<line>,<times run>".
is_file <- startsWith(lcov, "SF:")
files <- substring(lcov[is_file], nchar(paste0("SF:", getwd(), "/")) + 1L)
is_line <- startsWith(lcov, "DA:")
fields <- strsplit(sub("^DA:", "", lcov[is_line]), ",", fixed = TRUE)
line <- vapply(fields, `[[`, character(1), 1L)
times <- as.numeric(vapply(fields, `[[`, character(1), 2L))
run <- paste(files[cumsum(is_file)][is_line], line)[times > 0]

lines <- xml2::xml_find_all(report, "//class//line")
classes <- xml2::xml_find_first(lines, "ancestor::class")
where <- paste(
  xml2::xml_attr(classes, "filename"),
  xml2::xml_attr(lines, "number")
)
# Without any in both, the paths of the reports differ.
stopifnot(any(where %in% run))

new <- where %in% run & xml2::xml_attr(lines, "hits") == "0"
xml2::xml_set_attr(lines[new], "hits", "1")
xml2::write_xml(report, args[[1]])
message(
  sum(new),
  " more of ",
  length(lines),
  " lines are run by the Rust tests"
)
