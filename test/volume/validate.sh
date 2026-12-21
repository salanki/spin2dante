#!/bin/sh
set -e

echo "=== Volume Control E2E Test ==="
echo ""

echo "Waiting for devices to appear on the network..."
MAX_WAIT=90
elapsed=0
while [ $elapsed -lt $MAX_WAIT ]; do
    devices=$(netaudio device list 2>/dev/null || echo "")
    bridge_found=$(echo "$devices" | grep -c "SSVolume" || true)
    i2pipe_found=$(echo "$devices" | grep -c "i2pipe" || true)
    if [ "$bridge_found" -ge 1 ] && [ "$i2pipe_found" -ge 1 ]; then
        echo "Both devices found!"
        echo "$devices"
        break
    fi
    echo "  bridge=$bridge_found i2pipe=$i2pipe_found (${elapsed}s)"
    sleep 2
    elapsed=$((elapsed + 2))
done

if [ "$bridge_found" -lt 1 ] || [ "$i2pipe_found" -lt 1 ]; then
    echo "FAIL: devices did not appear within ${MAX_WAIT}s"
    exit 1
fi

echo ""
echo "=== Creating audio subscriptions ==="
bridge_short=$(echo "$devices" | grep "SSVolume" | awk '{print $1}')
bridge_full=$(echo "$devices" | grep "SSVolume" | awk '{print $1, $2}')
echo "Bridge: '$bridge_short'"

if netaudio subscription add --tx "01@${bridge_full}" --rx "01@i2pipe" 2>/dev/null; then
    bridge_name="$bridge_full"
else
    bridge_name="$bridge_short"
    netaudio subscription add --tx "01@${bridge_name}" --rx "01@i2pipe"
fi
netaudio subscription add --tx "02@${bridge_name}" --rx "02@i2pipe"
echo "Subscriptions created."

echo ""
echo "Starting scheduled tone after subscription"
: > /shared/start_audio
waited=0
while [ ! -f /shared/volume.json ]; do
    if [ "$waited" -ge 20 ]; then
        echo "FAIL: timed out waiting for the volume test source"
        exit 1
    fi
    sleep 1
    waited=$((waited + 1))
done

grep "bridge volume set to" /shared/bridge.log
python3 /validate.py
