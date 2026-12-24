#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"
shopt -s nocaseglob nocasematch nullglob
result=THIRD-PARTY-LICENSES.txt
crates="$(echo .rust/cargo/registry/src/*/)"
rule="$(printf '=%.0s' {1..80})"

list_crates() {
  bash dev.sh tree --locked --edges normal,no-proc-macro --target x86_64-pc-windows-gnu \
    --prefix none --format '{p}|{l}|{r}' | sed 's/ (\*)$//' | grep -v '^screenshotix ' | sort -u
}

find_texts() {
  local folder="$crates${1/ v/-}" repository="${2#https://github.com/*/}" spare text kept
  local texts=("$folder"/{licen[cs]e,notice}* "$folder"/src/*/licen[cs]e* "$folder"/fonts/*.txt)
  [[ ${#texts[@]} -gt 0 ]] || texts=("licenses/${repository%%/*}.txt")
  for spare in gpl apache zlib bsd; do
    kept=()
    for text in "${texts[@]}"; do
      [[ "${text##*/}" == *"$spare"* ]] || kept+=("$text")
    done
    [[ ${#kept[@]} -eq 0 ]] || texts=("${kept[@]}")
  done
  printf "%s|$1\n" "${texts[@]}"
}

join_same_texts() {
  awk -F'|' -v rule="$rule" '
    {
      text = ""
      while ((state = (getline line < $1)) > 0) {
        sub(/[ \t\r]+$/, "", line)
        text = text line "\n"
      }
      if (state < 0) {
        print "No licence text for " $2 > "/dev/stderr"
        exit 1
      }
      close($1)
      if (!(text in owners)) order[++count] = text
      owners[text] = owners[text] (owners[text] ? ", " : "") $2
    }
    END { for (i = 1; i <= count; i++) printf "\n%s\n%s\n%s\n\n%s", rule, owners[order[i]], rule, order[i] }
  '
}

crate_list="$(list_crates)"
{
  echo "Screenshotix includes these libraries. The texts of their licences are below."
  echo
  echo "$crate_list" | sed 's/|/ | /g'
  {
    while IFS='|' read -r name _ repository; do
      find_texts "$name" "$repository"
    done <<< "$crate_list"
    echo "licenses/rust.txt|Rust standard library"
    echo "licenses/mingw-w64.txt|MinGW-w64 runtime"
  } | join_same_texts
} > "$result"
