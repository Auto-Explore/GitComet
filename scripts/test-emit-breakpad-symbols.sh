#!/usr/bin/env bash
set -euo pipefail

repo_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
temp_dir="$(mktemp -d)"
trap 'rm -rf -- "$temp_dir"' EXIT

fake_bin="$temp_dir/bin"
mkdir -p "$fake_bin"

cat > "$fake_bin/dump_syms" <<'FAKE_DUMP_SYMS'
#!/usr/bin/env bash
set -euo pipefail

store=""
inlines=0
inputs=()
while [[ $# -gt 0 ]]; do
  case "$1" in
    --store) store="$2"; shift 2 ;;
    --arch) shift 2 ;;
    --inlines) inlines=1; shift ;;
    *) inputs+=("$1"); shift ;;
  esac
done

dwarf_name=""
dwarf_build=""
binary_name=""
binary_build=""
for input in "${inputs[@]}"; do
  read -r kind build < "$input"
  printf 'input %s -> %s\n' "$(basename "$input")" "$kind" >> "$FAKE_CALL_LOG"
  case "$kind" in
    dwarf) dwarf_name="$(basename "$input")"; dwarf_build="$build" ;;
    binary) binary_name="$(basename "$input")"; binary_build="$build" ;;
  esac
done

write_sym() {
  local module="$1"
  local build="$2"
  local with_debug_info="$3"
  local with_unwind="$4"
  local debug_id="0123456789ABCDEF0123456789ABCD${build#build-}0"

  mkdir -p "$store/$module/$debug_id"
  {
    printf 'MODULE Mac arm64 %s %s\n' "$debug_id" "$module"
    if [[ "$with_debug_info" -eq 1 ]]; then
      printf 'FILE 0 src/main.rs\nFUNC 1000 10 0 main\n'
      if [[ "$inlines" -eq 1 ]]; then
        printf 'INLINE 0 1000 0 1 1000 4\n'
      fi
    else
      printf 'PUBLIC 1000 0 main\n'
    fi
    if [[ "$with_unwind" -eq 1 ]]; then
      printf 'STACK CFI INIT 1000 10 .cfa: sp 0 + .ra: x30\n'
    fi
  } > "$store/$module/$debug_id/$module.sym"
}

if [[ -n "$dwarf_name" && -n "$binary_name" && "$dwarf_build" == "$binary_build" ]]; then
  write_sym "$binary_name" "$dwarf_build" 1 "${FAKE_HAS_CFI:-1}"
  exit 0
fi
if [[ -n "$dwarf_name" ]]; then
  write_sym "$dwarf_name" "$dwarf_build" 1 0
fi
if [[ -n "$binary_name" ]]; then
  write_sym "$binary_name" "$binary_build" 0 1
fi
FAKE_DUMP_SYMS
chmod +x "$fake_bin/dump_syms"

run_emit() {
  local case_name="$1"
  local binary_build="$2"
  shift 2
  local case_dir="$temp_dir/$case_name"

  mkdir -p "$case_dir/gitcomet.dSYM/Contents/Resources/DWARF"
  printf 'dwarf build-1\n' > "$case_dir/gitcomet.dSYM/Contents/Resources/DWARF/gitcomet-0123abcd"
  printf 'binary %s\n' "$binary_build" > "$case_dir/gitcomet"
  : > "$case_dir/calls.txt"

  (
    cd "$case_dir"
    PATH="$fake_bin:$PATH" \
      FAKE_CALL_LOG="$case_dir/calls.txt" \
      "$repo_dir/scripts/emit-breakpad-symbols.sh" \
        --store "$case_dir/store" \
        --arch arm64 \
        --min-bytes 1 \
        "$@" \
        > "$case_dir/stdout.txt" \
        2> "$case_dir/stderr.txt"
  )
}

expect_exit() {
  local case_name="$1"
  local expected_status="$2"
  local actual_status=0
  shift 2

  run_emit "$case_name" "$@" || actual_status=$?
  if [[ "$actual_status" -ne "$expected_status" ]]; then
    printf 'emit-breakpad-symbols.sh exited %s for %s, expected %s. Its stderr:\n' \
      "$actual_status" "$case_name" "$expected_status" >&2
    cat "$temp_dir/$case_name/stderr.txt" >&2
    exit 1
  fi
}

expect_calls() {
  local case_name="$1"
  local expected="$2"
  local actual

  actual="$(cat "$temp_dir/$case_name/calls.txt")"
  if [[ "$actual" != "$expected" ]]; then
    printf 'Unexpected dump_syms inputs for %s.\n--- expected\n%s\n--- actual\n%s\n' \
      "$case_name" "$expected" "$actual" >&2
    exit 1
  fi
}

expect_output() {
  local case_name="$1"
  local stream="$2"
  local expected="$3"
  local output_file="$temp_dir/$case_name/$stream.txt"

  if ! grep -Fq -- "$expected" "$output_file"; then
    printf 'Expected %s %s to contain:\n%s\n--- actual\n' "$case_name" "$stream" "$expected" >&2
    cat "$output_file" >&2
    exit 1
  fi
}

expect_store() {
  local case_name="$1"
  local expected="$2"
  local actual

  actual=""
  if [[ -d "$temp_dir/$case_name/store" ]]; then
    actual="$(cd "$temp_dir/$case_name" && find store -type f | sort)"
  fi
  if [[ "$actual" != "$expected" ]]; then
    printf 'Unexpected symbol store contents for %s.\n--- expected\n%s\n--- actual\n%s\n' \
      "$case_name" "$expected" "$actual" >&2
    exit 1
  fi
}

expect_exit dsym-with-binary 0 build-1 \
  --input gitcomet.dSYM --module-name gitcomet --unwind-binary gitcomet
expect_calls dsym-with-binary "input gitcomet-0123abcd -> dwarf
input gitcomet -> binary"
expect_output dsym-with-binary stdout "  CFI: present"
expect_store dsym-with-binary "store/gitcomet/0123456789ABCDEF0123456789ABCD10/gitcomet.sym"

expect_exit dsym-with-renamed-binary 0 build-1 \
  --input gitcomet.dSYM --module-name renamed --unwind-binary gitcomet
expect_store dsym-with-renamed-binary "store/renamed/0123456789ABCDEF0123456789ABCD10/renamed.sym"

mkdir -p "$temp_dir/dsym-with-ds-store/gitcomet.dSYM/Contents/Resources/DWARF"
printf 'finder metadata\n' > "$temp_dir/dsym-with-ds-store/gitcomet.dSYM/Contents/Resources/DWARF/.DS_Store"
expect_exit dsym-with-ds-store 0 build-1 \
  --input gitcomet.dSYM --module-name gitcomet --unwind-binary gitcomet
expect_calls dsym-with-ds-store "input gitcomet-0123abcd -> dwarf
input gitcomet -> binary"

FAKE_HAS_CFI=0 expect_exit dsym-without-cfi 1 build-1 \
  --input gitcomet.dSYM --module-name gitcomet --unwind-binary gitcomet
expect_output dsym-without-cfi stderr "Symbol file has no STACK records"
expect_store dsym-without-cfi ""

expect_exit dsym-without-binary 2 build-1 \
  --input gitcomet.dSYM --module-name gitcomet
expect_calls dsym-without-binary ""
expect_output dsym-without-binary stderr \
  "--unwind-binary is required for a .dSYM: gitcomet.dSYM"
expect_store dsym-without-binary ""

expect_exit dsym-with-other-build 1 build-2 \
  --input gitcomet.dSYM --module-name gitcomet --unwind-binary gitcomet
expect_output dsym-with-other-build stderr \
  "dump_syms wrote 2 symbol files for gitcomet.dSYM and gitcomet, so they are not the same build:"
expect_output dsym-with-other-build stderr "  gitcomet-0123abcd/0123456789ABCDEF0123456789ABCD10/gitcomet-0123abcd.sym"
expect_output dsym-with-other-build stderr "  gitcomet/0123456789ABCDEF0123456789ABCD20/gitcomet.sym"
expect_store dsym-with-other-build ""

expect_exit binary-input-with-unwind-binary 2 build-1 \
  --input gitcomet --unwind-binary gitcomet
expect_calls binary-input-with-unwind-binary ""
expect_output binary-input-with-unwind-binary stderr "--unwind-binary only applies to a .dSYM input: gitcomet"
expect_store binary-input-with-unwind-binary ""

expect_exit missing-unwind-binary 1 build-1 \
  --input gitcomet.dSYM --module-name gitcomet --unwind-binary missing/gitcomet
expect_calls missing-unwind-binary ""
expect_output missing-unwind-binary stderr "Unwind binary not found: missing/gitcomet"
expect_store missing-unwind-binary ""

printf '%s\n' 'Breakpad symbol emission tests passed.'
