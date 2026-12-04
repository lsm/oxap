#!/bin/sh
set -eu

case "$*" in
    '--no-extensions --mode rpc'|'--mode rpc --no-extensions') ;;
    *) exit 9 ;;
esac
count=0
while IFS= read -r line; do
    printf '%s\n' "$line" >> "$PI_RPC_LOG"
    count=$((count + 1))
    id=native-session
    streaming=false
    case "${PI_RPC_MODE:-idle}:$count" in
        crashed:2) exit 17 ;;
        streaming:1) streaming=true ;;
        unexpected:2) printf '%s\n' '{"type":"agent_start"}' ;;
        changed:"${PI_RPC_CHANGED_AFTER:-2}") id=foreign-session ;;
    esac
    printf '{"type":"response","id":"req_%d","command":"get_state","success":true,"data":{"thinkingLevel":"off","isStreaming":%s,"isCompacting":false,"steeringMode":"all","followUpMode":"all","sessionId":"%s","sessionFile":"%s","messageCount":0,"pendingMessageCount":0,"model":{"id":"fixture-model","provider":"fixture"}}}\n' "$count" "$streaming" "$id" "${PI_RPC_FILE:-}"
done
printf 'eof\n' >> "$PI_RPC_LOG"
