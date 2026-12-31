#!/usr/bin/env bash
set -euo pipefail

repo_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
temp_dir="$(mktemp -d)"
trap 'rm -rf -- "$temp_dir"' EXIT

fake_bin="$temp_dir/bin"
mkdir -p "$fake_bin"

cat > "$fake_bin/xcrun" <<'FAKE_XCRUN'
#!/usr/bin/env bash
set -euo pipefail

case "${1:-} ${2:-}" in
  "notarytool submit")
    printf 'notarytool submit\n' >> "$FAKE_CALL_LOG"
    if [[ "${FAKE_NO_ID:-}" == 1 ]]; then
      printf '  status: %s\n' "$FAKE_NOTARY_STATUS"
      exit 0
    fi
    submission_id="17f5cf05-712a-4d28-ae45-6317fdabc149"
    printf 'Conducting pre-submission checks for %s and initiating connection to the Apple notary service...\n' "$(basename "$3")"
    printf 'Submission ID received\n  id: %s\n' "$submission_id"
    printf 'Successfully uploaded file\n  id: %s\n  path: %s\n' "$submission_id" "$3"
    if [[ " $* " != *" --wait "* || -z "$FAKE_NOTARY_STATUS" ]]; then
      exit 0
    fi
    printf 'Waiting for processing to complete. Wait timeout is set to 7200.0 second(s).\n\n'
    printf 'Current status: In Progress...\n'
    if [[ "$FAKE_NOTARY_STATUS" == "In Progress" ]]; then
      printf 'Error: Timeout waiting for submission to complete.\n' >&2
      exit 75
    fi
    printf 'Current status: %s........Processing complete\n' "$FAKE_NOTARY_STATUS"
    printf '  id: %s\n  status: %s\n\n' "$submission_id" "$FAKE_NOTARY_STATUS"
    ;;
  "notarytool info")
    printf 'notarytool info %s\n' "$3" >> "$FAKE_CALL_LOG"
    printf '  status: %s\n' "$FAKE_NOTARY_STATUS"
    ;;
  "notarytool log")
    printf 'notarytool log %s\n' "$3" >> "$FAKE_CALL_LOG"
    printf '{"status": "%s", "issues": [{"message": "The signature of the binary is invalid."}]}\n' "$FAKE_NOTARY_STATUS"
    ;;
  "stapler staple" | "stapler validate")
    if [[ $# -ne 4 || "$3" != "-v" ]]; then
      printf 'Expected xcrun stapler <action> -v <path>, got: xcrun %s\n' "$*" >&2
      exit 91
    fi
    target_name="$(basename "$4")"
    printf 'stapler %s %s\n' "$2" "$target_name" >> "$FAKE_CALL_LOG"
    if [[ "$2 $target_name" == "$FAKE_STAPLER_FAIL_CALL" ]]; then
      failures_file="$FAKE_STATE_DIR/stapler-failures"
      failures="$(cat "$failures_file" 2>/dev/null || printf '0')"
      if [[ "$failures" -lt "$FAKE_STAPLER_FAIL_TIMES" ]]; then
        printf '%s\n' "$((failures + 1))" > "$failures_file"
        printf 'error is Error Domain=NSURLErrorDomain Code=-1005 "The network connection was lost."\n' >&2
        printf 'The staple and validate action failed! Error 68.\n' >&2
        exit 68
      fi
    fi
    printf 'The staple and validate action worked!\n'
    ;;
  *)
    printf 'Unexpected xcrun command: %s\n' "$*" >&2
    exit 90
    ;;
esac
FAKE_XCRUN

cat > "$fake_bin/sleep" <<'FAKE_SLEEP'
#!/usr/bin/env bash
printf 'sleep %s\n' "$*" >> "$FAKE_CALL_LOG"
FAKE_SLEEP

for tool in codesign spctl; do
  cat > "$fake_bin/$tool" <<FAKE_TOOL
#!/usr/bin/env bash
printf '%s\n' '$tool' >> "\$FAKE_CALL_LOG"
FAKE_TOOL
done

chmod +x "$fake_bin"/*

release_root="gitcomet-v0.0.0-test-macos-x86_64"
dmg_name="${release_root}.dmg"

run_notarize() {
  local case_name="$1"
  local notary_status="$2"
  local fail_call="$3"
  local fail_times="$4"
  local case_dir="$temp_dir/$case_name"
  local app_dir="$case_dir/dist/stage/$release_root/GitComet.app"

  mkdir -p "$app_dir/Contents/MacOS" "$case_dir/state"
  printf '#!/bin/sh\n' > "$app_dir/Contents/MacOS/gitcomet"
  chmod +x "$app_dir/Contents/MacOS/gitcomet"
  printf 'synthetic dmg' > "$case_dir/dist/$dmg_name"
  printf 'synthetic key' > "$case_dir/AuthKey_TEST.p8"
  : > "$case_dir/calls.txt"

  PATH="$fake_bin:$PATH" \
    FAKE_CALL_LOG="$case_dir/calls.txt" \
    FAKE_STATE_DIR="$case_dir/state" \
    FAKE_NOTARY_STATUS="$notary_status" \
    FAKE_STAPLER_FAIL_CALL="$fail_call" \
    FAKE_STAPLER_FAIL_TIMES="$fail_times" \
    "$repo_dir/scripts/notarize-macos.sh" \
      --version 0.0.0-test \
      --arch x86_64 \
      --out-dir "$case_dir/dist" \
      --api-key "$case_dir/AuthKey_TEST.p8" \
      --key-id TEST \
      --issuer 00000000-0000-4000-8000-000000000000 \
      > "$case_dir/stdout.txt" \
      2> "$case_dir/stderr.txt"
}

expect_exit() {
  local case_name="$1"
  local expected_status="$2"
  local actual_status=0
  shift 2

  run_notarize "$case_name" "$@" || actual_status=$?
  if [[ "$actual_status" -ne "$expected_status" ]]; then
    printf 'notarize-macos.sh exited %s for %s, expected %s. Its stderr:\n' \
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
    printf 'Unexpected call sequence for %s.\n--- expected\n%s\n--- actual\n%s\n' \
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

expect_exit clean 0 Accepted none 0
expect_calls clean "notarytool submit
stapler staple GitComet.app
stapler staple $dmg_name
stapler validate GitComet.app
stapler validate $dmg_name
codesign
spctl
spctl
spctl"

expect_exit dmg-staple-drops-once 0 Accepted "staple $dmg_name" 1
expect_calls dmg-staple-drops-once "notarytool submit
stapler staple GitComet.app
stapler staple $dmg_name
sleep 10
stapler staple $dmg_name
stapler validate GitComet.app
stapler validate $dmg_name
codesign
spctl
spctl
spctl"
expect_output dmg-staple-drops-once stdout \
  "::warning title=Stapler retry::xcrun stapler staple failed for $temp_dir/dmg-staple-drops-once/dist/$dmg_name (exit 68); retrying in 10s (attempt 2 of 5)."

expect_exit app-validate-drops-twice 0 Accepted "validate GitComet.app" 2
expect_calls app-validate-drops-twice "notarytool submit
stapler staple GitComet.app
stapler staple $dmg_name
stapler validate GitComet.app
sleep 10
stapler validate GitComet.app
sleep 20
stapler validate GitComet.app
stapler validate $dmg_name
codesign
spctl
spctl
spctl"

expect_exit dmg-staple-stays-down 68 Accepted "staple $dmg_name" 99
expect_calls dmg-staple-stays-down "notarytool submit
stapler staple GitComet.app
stapler staple $dmg_name
sleep 10
stapler staple $dmg_name
sleep 20
stapler staple $dmg_name
sleep 40
stapler staple $dmg_name
sleep 80
stapler staple $dmg_name"
expect_output dmg-staple-stays-down stderr \
  "::error title=Stapler failed::xcrun stapler staple failed 5 times for $temp_dir/dmg-staple-stays-down/dist/$dmg_name (last exit status 68) after Apple accepted the notarization; see docs/macos-release-signing.md."

expect_exit notary-invalid 1 Invalid none 0
expect_calls notary-invalid "notarytool submit
notarytool log 17f5cf05-712a-4d28-ae45-6317fdabc149"
expect_output notary-invalid stderr \
  "::error title=Notarization not accepted::Apple's notary service reported status 'Invalid' for submission 17f5cf05-712a-4d28-ae45-6317fdabc149, so there is no ticket to staple. Its log follows."
expect_output notary-invalid stdout '"message": "The signature of the binary is invalid."'

FAKE_NO_ID=1 expect_exit notary-invalid-no-id 1 Invalid none 0
expect_calls notary-invalid-no-id "notarytool submit"
expect_output notary-invalid-no-id stderr "Apple returned 'Invalid' without a submission ID"

expect_exit notary-wait-times-out 75 "In Progress" none 0
expect_calls notary-wait-times-out "notarytool submit
notarytool info 17f5cf05-712a-4d28-ae45-6317fdabc149"
expect_output notary-wait-times-out stdout \
  "Submission did not complete successfully; current status for 17f5cf05-712a-4d28-ae45-6317fdabc149:"

expect_exit notary-result-missing 1 "" none 0
expect_calls notary-result-missing "notarytool submit"
expect_output notary-result-missing stderr \
  "::error title=Notarization status unknown::notarytool exited 0 without a '  status:' line, so whether Apple accepted the DMG is unknown; its output is above."

printf '%s\n' 'macOS notarization tests passed.'
