test_that("no fixture is missing", {
  files <- lapply(names(fixtures_count), function(format) {
    list.files(fixture(format), recursive = TRUE)
  })

  expect_equal(lengths(files), unname(fixtures_count))
})
