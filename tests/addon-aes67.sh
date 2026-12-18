#!/usr/bin/env bash
# Exercise real HA argument construction without launching a bridge.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export work
sed -e 's|^OPTIONS_FILE=.*|OPTIONS_FILE="$work/options.json"|' \
    -e 's|/share/tmp_|$work/tmp_|' -e 's|/usr/local/bin/spin2dante|"$work/stub"|' \
    -e '/^set +e/,$d' addons/spin2dante/run.sh > "$work/run"
echo 'wait' >> "$work/run"
cat > "$work/stub" <<'STUB'
#!/bin/bash
printf '%s\n' "$@" > "$work/args-$INFERNO_PROCESS_ID"
STUB
chmod +x "$work/stub"
bashio::config() {
    case "$1" in
        dante_bind) echo lo ;;
        *) echo 0 ;;
    esac
}
bashio::log.info() { :; }
bashio::log.fatal() { echo "$*" >&2; }
export -f bashio::config bashio::log.info bashio::log.fatal
cat > "$work/base" <<'JSON'
{"bridges":[
    {"id":"a","name":"A","process_id":1,"alt_port":14000,"buffer_ms":5,"url":"ws://localhost"},
    {"id":"b","name":"B","process_id":2,"alt_port":14010,"buffer_ms":5,"url":"ws://localhost",
     "aes67_group":"239.69.1.42","aes67_gmid":"01-23-45-67-89-AB-CD-EF"}
]}
JSON
cp "$work/base" "$work/options.json"
bash "$work/run"
if grep -q aes67 "$work/args-1"; then exit 1; fi
diff -u <(printf '%s\n' --aes67-group 239.69.1.42 --aes67-gmid 01-23-45-67-89-AB-CD-EF) \
        <(tail -n4 "$work/args-2")
rm "$work"/args-*
for invalid in 'del(.bridges[1].aes67_group)' 'del(.bridges[1].aes67_gmid)' \
    '.bridges[1].aes67_gmid="invalid"' '.bridges[1].aes67_group="239.256.1.2"' \
    '.bridges[1].report_dante_subscriber=true' \
    '.bridges[0] += (.bridges[1] | {aes67_group,aes67_gmid})'; do
    jq "$invalid" "$work/base" > "$work/options.json"
    if bash "$work/run" 2>"$work/errors"; then exit 1; fi
    grep -Eqi 'aes67' "$work/errors"
    [[ ! -f "$work/args-1" && ! -f "$work/args-2" ]]
done
