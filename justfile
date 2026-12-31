export LANG := "en_US.UTF-8"
export LC_ALL := "en_US.UTF-8"

alias fmt := format
alias doc := build
alias lint := check

# List all available commands
default:
    @just --list

# Format all R and Rust source files
format:
    @air format .
    @cargo fmt --manifest-path src/rust/Cargo.toml
    @echo "✅ All files formatted!"

# Check all source files with jarl and clippy
check:
    @jarl check .
    @Rscript -e "devtools::spell_check()"
    @cargo clippy --manifest-path src/rust/Cargo.toml --workspace --all-targets -- -D warnings
    @echo "✅ All checks passed!"

# Clean up build artifacts
clean:
    cargo clean --manifest-path src/rust/Cargo.toml
    @echo "✅ Cleaned up!"

# Update the bindings and build the package
build:
    @savvy-cli update .
    @Rscript -e "devtools::document()"
    @echo "✅ Package built successfully!"

# It removes what was built in src/ before and after, as R would install the
# debug build that load_all() leaves there, and load_all() use the release one.
# Install a release build into R's library
install:
    @rm -f src/*.o src/ferry.so src/ferry.dll
    SAVVY_PROFILE=release R CMD INSTALL .
    @rm -f src/*.o src/ferry.so src/ferry.dll
    @echo "✅ Package installed successfully!"

# Run all tests for R and Rust
test:
    Rscript -e "pkgbuild::compile_dll()"
    TESTTHAT_CPUS=4 Rscript -e "devtools::test(reporter = 'summary')"
    cargo test --quiet --manifest-path src/rust/Cargo.toml --workspace

# Fuzz the parsers, all of them or e.g. "dta sav"
fuzz seconds="60" targets="":
    @tools/checks/fuzz.sh {{seconds}} {{quote(targets)}}

# Download the test fixtures
fixtures:
    @Rscript tools/download-fixtures.R

# Put the sources of the Rust dependencies in the package, to build it offline
vendor:
    COPYFILE_DISABLE=1 Rscript -e "rextendr::vendor_crates(clean = TRUE)"
    @Rscript -e 'files <- utils::untar("src/rust/vendor.tar.xz", list = TRUE, tar = "internal"); bad <- grep("(^|/)[.]_", files, value = TRUE); if (length(bad)) stop(length(bad), " AppleDouble files in src/rust/vendor.tar.xz", call. = FALSE)'
    @echo "✅ Crates vendored!"

# Build the package tarball
pkg-build:
    Rscript -e "devtools::build(path = '.')"
    @echo "✅ Package built successfully!"

# Run R CMD check on the package
pkg-check:
    Rscript -e 'devtools::check(document = FALSE, remote = TRUE, error_on = "warning")'

# Render the documentations and build the site
site:
    @Rscript tools/build-site.R
    @open docs/index.html || true
    @echo "✅ Site built successfully!"

# Update the wordlist for spell checking
update-wordlist:
    Rscript -e "spelling::update_wordlist(confirm = FALSE)"
    @echo "✅ Wordlist updated successfully!"
