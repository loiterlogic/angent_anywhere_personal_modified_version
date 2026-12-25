#!/usr/bin/env bash
# Smoke-probe the local aa-gateway (127.0.0.1:18832) using its master API key.
set -euo pipefail
CONFIG="${GATEWAY_CONFIG:-$HOME/.agentary/desktop/gateway.json}"
BASE="http://127.0.0.1:${GATEWAY_PORT:-18832}"
KEY="$(python3 -c "import json;print(json.load(open('$CONFIG'))['apiKey'])")"

echo "== /v1/models"
curl -sS -H "Authorization: Bearer $KEY" "$BASE/v1/models" | python3 -m json.tool | head -40

MODEL="${GATEWAY_MODEL:-}"
if [ -z "$MODEL" ]; then
  MODEL="$(curl -sS -H "Authorization: Bearer $KEY" "$BASE/v1/models" | python3 -c 'import json,sys;d=json.load(sys.stdin);print(d["data"][0]["id"] if d.get("data") else "")')"
fi
if [ -z "$MODEL" ]; then
  echo "no whitelisted model — enable one on the desktop gateway page first" >&2
  exit 1
fi
echo "== chat ($MODEL)"
curl -sS -H "Authorization: Bearer $KEY" -H 'Content-Type: application/json' \
  -d "{\"model\":\"$MODEL\",\"max_tokens\":64,\"messages\":[{\"role\":\"user\",\"content\":\"用一句话回答：1+1=?\"}]}" \
  "$BASE/v1/chat/completions" | python3 -m json.tool | head -40

echo "== stream ($MODEL)"
curl -sS -N -H "Authorization: Bearer $KEY" -H 'Content-Type: application/json' \
  -d "{\"model\":\"$MODEL\",\"max_tokens\":64,\"stream\":true,\"messages\":[{\"role\":\"user\",\"content\":\"用一句话回答：1+1=?\"}]}" \
  "$BASE/v1/chat/completions" | head -20
