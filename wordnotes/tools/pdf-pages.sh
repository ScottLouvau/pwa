#!/bin/bash
# Saves each page of a PDF as page-001.jpg ..., several at a time. Needs pdftoppm (brew install poppler).
#   tools/pdf-pages.sh "Notebook.pdf" output-folder
# Pages that are already there are skipped, so it can be stopped and run again.
export PDF="$1" OUT="$2"
mkdir -p "$OUT" || exit 1
COUNT=$(pdfinfo "$PDF" | awk '/^Pages/ { print $2 }')

save_page() {
  NAME="$OUT/page-$(printf %03d "$1")"
  [ -s "$NAME.jpg" ] || { pdftoppm -jpeg -r 100 -f "$1" -l "$1" -singlefile "$PDF" "$NAME.part" && mv "$NAME.part.jpg" "$NAME.jpg"; }
}
export -f save_page
seq "$COUNT" | xargs -P "$(getconf _NPROCESSORS_ONLN)" -I{} bash -c 'save_page {}'
echo "$PDF: $(ls "$OUT" | grep -c 'page-[0-9]*\.jpg') of $COUNT pages"
