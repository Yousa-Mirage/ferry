# Convert the cases.json export.c wrote to directory `from` to `to`/cases.rds:
# what is in the files, a list with an element per test case (see export.c for
# its fields).
#
# Usage: Rscript cases.R <from> <to>

args <- commandArgs(trailingOnly = TRUE)
from <- args[[1L]]
to <- args[[2L]]

json <- file.path(from, "cases.json")
cases <- jsonlite::read_json(json, simplifyVector = FALSE)
saveRDS(cases, file.path(to, "cases.rds"), version = 3, compress = "xz")
