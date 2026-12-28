Sys.setenv(NOT_CRAN = "true", DEBUG = "true")

agents_path <- "AGENTS.md"
hidden_agents_path <- ".AGENTS.md.pkgdown-hidden"

if (file.exists("README.qmd")) {
  devtools::build_readme(quiet = TRUE)
}

restore_agents <- function() {
  if (file.exists(hidden_agents_path) && !file.exists(agents_path)) {
    file.rename(hidden_agents_path, agents_path)
  }
}

if (file.exists(agents_path)) {
  ok <- file.rename(agents_path, hidden_agents_path)

  if (!ok) {
    stop("Failed to hide AGENTS.md before building the site.", call. = FALSE)
  }
}

tryCatch(
  {
    pkgdown::init_site()
    pkgdown::build_site(
      preview = FALSE,
      devel = TRUE,
      lazy = TRUE,
      install = TRUE
    )
  },
  finally = restore_agents()
)

unlink("docs/AGENTS.html")
unlink("docs/dev/AGENTS.html")
unlink("docs/AGENTS.md")
unlink("docs/dev/AGENTS.md")
