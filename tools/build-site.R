Sys.setenv(NOT_CRAN = "true", DEBUG = "true")

agents_path <- "AGENTS.md"
hidden_agents_path <- ".AGENTS.md.pkgdown-hidden"

# Install the package once, for the README and the site.
# devtools::build_readme() would install it with pak, which takes longer.
library_dir <- tempfile("library-")
dir.create(library_dir)
callr::rcmd(
  "INSTALL",
  c("--no-test-load", paste0("--library=", library_dir), "."),
  env = c(callr::rcmd_safe_env(), DEBUG = "true"),
  fail_on_status = TRUE
)
.libPaths(c(library_dir, .libPaths()))
# For the R processes that Quarto starts.
Sys.setenv(R_LIBS = paste(.libPaths(), collapse = .Platform$path.sep))

quarto::quarto_render("README.qmd", quiet = TRUE)
quarto::quarto_render("zh/README.qmd", quiet = TRUE)
# Or the search of the English pages would find those of the last build.
unlink("docs/zh", recursive = TRUE)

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
      # Pages whose source didn't change have the navigation bar too.
      lazy = FALSE,
      install = FALSE
    )
  },
  finally = restore_agents()
)

unlink("docs/AGENTS.html")
unlink("docs/dev/AGENTS.html")
unlink("docs/AGENTS.md")
unlink("docs/dev/AGENTS.md")

source("tools/build-site-zh.R")
