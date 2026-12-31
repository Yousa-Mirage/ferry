# Build the Chinese pages of the site, docs/zh/, from zh/: the home page and the
# articles. The reference and the changelog are only in English.
#
# Usage, from the package root, after the English site was built in docs/:
#   Rscript tools/build-site-zh.R
#
# pkgdown builds sites of one language, so this has it build another one, from a
# copy of the package in which the Chinese texts take the place of the English.

stopifnot("Build the English site first" = file.exists("docs/index.html"))

# Whether the last commit of a text is older than that of the original.
last_commit <- function(path) {
  time <- system2("git", c("log", "-1", "--format=%ct", "--", path), TRUE)
  if (length(time) == 1L) as.numeric(time) else Inf
}
originals <- c(
  "README.qmd" = "zh/README.qmd",
  "vignettes/articles/benchmark.qmd" = "zh/articles/benchmark.qmd",
  "vignettes/articles/details.qmd" = "zh/articles/details.qmd"
)
for (original in names(originals)) {
  translation <- originals[[original]]
  if (last_commit(translation) < last_commit(original)) {
    message(translation, " may be outdated: ", original, " changed after it.")
  }
}

source_dir <- tempfile("ferry-zh-")
dir.create(file.path(source_dir, "vignettes"), recursive = TRUE)
# Quarto fails with a path that has a symbolic link, as on macOS.
source_dir <- normalizePath(source_dir)
copied <- file.copy(
  c("DESCRIPTION", "NAMESPACE", "LICENSE", "LICENSE.md", "R", "man", "bench"),
  source_dir,
  recursive = TRUE
)
copied <- c(
  copied,
  file.copy("pkgdown", source_dir, recursive = TRUE),
  file.copy("zh/articles", file.path(source_dir, "vignettes"), recursive = TRUE)
)
stopifnot(copied)
readme <- readLines("zh/README.md", encoding = "UTF-8")
readme <- sub('src="../man/', 'src="man/', readme, fixed = TRUE)
writeLines(readme, file.path(source_dir, "README.md"), useBytes = TRUE)

config <- yaml::read_yaml("_pkgdown.yml")
chinese <- yaml::read_yaml("zh/_pkgdown.yml")
config[names(chinese)] <- chinese
yaml::write_yaml(config, file.path(source_dir, "_pkgdown.yml"))

unlink("docs/zh", recursive = TRUE)
pkg <- pkgdown::as_pkgdown(
  source_dir,
  override = list(destination = file.path(normalizePath("docs"), "zh"))
)
pkgdown::init_site(pkg)
pkgdown::build_home(pkg, preview = FALSE)
pkgdown::build_articles(pkg, preview = FALSE)
pkgdown::build_search(pkg)

edit_page <- function(path, edit) {
  page <- readLines(path, encoding = "UTF-8")
  writeLines(edit(page), path, useBytes = TRUE)
}

pages <- list.files("docs/zh", pattern = "[.]html$", recursive = TRUE)
for (page in pages) {
  up <- strrep("../", lengths(strsplit(page, "/", fixed = TRUE)))
  # Pages that both languages have link to each other.
  has_english <- file.exists(file.path("docs", page))
  edit_page(file.path("docs/zh", page), function(html) {
    html <- sub('<html lang="zh_CN"', '<html lang="zh-CN"', html, fixed = TRUE)
    # Functions, which pkgdown links to, are on English pages.
    here <- sub("../", "", up, fixed = TRUE)
    html <- gsub(
      paste0('href="', here, "reference/"),
      paste0('href="', up, "reference/"),
      html,
      fixed = TRUE
    )
    html <- gsub("vignettes/articles/", "zh/articles/", html, fixed = TRUE)
    if (has_english) {
      html <- sub(
        paste0('href="', up, 'index.html">English'),
        paste0('href="', up, page, '">English'),
        html,
        fixed = TRUE
      )
    }
    html
  })
  if (has_english) {
    here <- sub("../", "", up, fixed = TRUE)
    edit_page(file.path("docs", page), function(html) {
      sub(
        paste0('href="', here, 'zh/index.html">'),
        paste0('href="', here, "zh/", page, '">'),
        html,
        fixed = TRUE
      )
    })
  }
}
