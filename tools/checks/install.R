# Installing release builds of ferry for the scripts in this directory, which
# source() this file from the package root. They are for developers, on macOS or
# Linux, and need callr (a dependency of devtools).

# Install ferry from the working copy, and as it was at each of the git
# revisions `revisions` (such as "origin/main" or a commit), all at once. Returns
# the libraries they are in, which last as long as this R session, named by
# `revisions` and "working copy".
install_ferry <- function(revisions = character()) {
  sources <- c(lapply(revisions, checkout), list(copy_of_working_copy()))
  names(sources) <- c(revisions, "working copy")
  message("Installing ferry: ", toString(names(sources)))
  installs <- lapply(sources, function(source) {
    library <- tempfile("library-")
    dir.create(library)
    args <- c("--no-docs", "--no-test-load", paste0("--library=", library))
    # Not the debug build devtools asks for.
    env <- c(callr::rcmd_safe_env(), DEBUG = "", SAVVY_PROFILE = "release")
    log <- tempfile("install-")
    process <- callr::rcmd_bg(
      "INSTALL",
      c(args, source),
      stdout = log,
      stderr = "2>&1",
      env = env
    )
    list(library = library, process = process, log = log)
  })
  vapply(
    installs,
    function(install) {
      install$process$wait()
      if (install$process$get_exit_status() != 0L) {
        writeLines(readLines(install$log))
        stop("Installing ferry failed, see above.", call. = FALSE)
      }
      install$library
    },
    character(1)
  )
}

# The files of `revision`, in a new directory.
checkout <- function(revision) {
  archive <- tempfile(fileext = ".tar")
  git("archive", "--output", archive, revision)
  dir <- tempfile("ferry-")
  utils::untar(archive, exdir = dir)
  dir
}

# The files of the working copy but for the ignored ones, in a new directory:
# a build in the working copy itself could reuse objects of a debug build.
copy_of_working_copy <- function() {
  files <- git("ls-files", "--cached", "--others", "--exclude-standard")
  files <- files[file.exists(files)]
  dir <- tempfile("ferry-")
  for (subdir in unique(dirname(files))) {
    dir.create(file.path(dir, subdir), recursive = TRUE, showWarnings = FALSE)
  }
  file.copy(files, file.path(dir, files), copy.mode = TRUE)
  dir
}

git <- function(...) {
  out <- suppressWarnings(system2("git", shQuote(c(...)), stdout = TRUE))
  if (!is.null(attr(out, "status"))) {
    stop("git ", toString(c(...)), " failed.", call. = FALSE)
  }
  out
}

# Call `f` with the arguments `...` in a new R session that finds ferry in
# `library`, without waiting for it.
in_background <- function(library, f, ...) {
  callr::r_bg(f, list(...), libpath = c(library, .libPaths()))
}
