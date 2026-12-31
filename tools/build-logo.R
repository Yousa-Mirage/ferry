# Makes the logo of the package, man/figures/logo.png, and the icons of the
# site, pkgdown/favicon/, from tools/logo.svg.
#
# Usage, from the package root (needs rsvg and magick):
#   Rscript tools/build-logo.R

svg <- "tools/logo.svg"
icons <- "pkgdown/favicon"
dir.create("man/figures", showWarnings = FALSE, recursive = TRUE)
dir.create(icons, showWarnings = FALSE, recursive = TRUE)

rsvg::rsvg_png(svg, "man/figures/logo.png", width = 520)

# The logo in a square of `size` pixels, with a margin for those that systems
# cut the corners off, which have no transparent background either.
icon <- function(size, margin = 0, background = "none") {
  height <- round(size * (1 - 2 * margin))
  logo <- magick::image_read(rsvg::rsvg_png(svg, height = height))
  magick::image_extent(
    logo,
    paste0(size, "x", size),
    gravity = "center",
    color = background
  )
}
write_icon <- function(image, name, format = "png") {
  magick::image_write(image, file.path(icons, name), format = format)
}

file.copy(svg, file.path(icons, "favicon.svg"), overwrite = TRUE)
write_icon(icon(96), "favicon-96x96.png")
write_icon(
  do.call(c, lapply(c(16, 32, 48), icon)),
  "favicon.ico",
  format = "ico"
)
write_icon(icon(180, 0.06, "white"), "apple-touch-icon.png")
for (size in c(192, 512)) {
  write_icon(
    icon(size, 0.1, "white"),
    sprintf("web-app-manifest-%1$dx%1$d.png", size)
  )
}

manifest <- list(
  name = "ferry",
  short_name = "ferry",
  icons = lapply(c("192x192", "512x512"), function(size) {
    list(
      src = paste0("/web-app-manifest-", size, ".png"),
      sizes = size,
      type = "image/png",
      purpose = "maskable"
    )
  }),
  theme_color = "#ffffff",
  background_color = "#ffffff",
  display = "standalone"
)
jsonlite::write_json(
  manifest,
  file.path(icons, "site.webmanifest"),
  auto_unbox = TRUE,
  pretty = TRUE
)
