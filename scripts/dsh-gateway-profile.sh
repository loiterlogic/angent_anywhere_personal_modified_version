#!/usr/bin/env bash
# Add an OpenAI-compatible `agentary-gateway` provider to the DSH desktop
# profile, pointing at the local aa-gateway (127.0.0.1:18832). The existing
# plugins and the 8326 channel gateway are left untouched.
set -euo pipefail

DSH_HOME="${DSH_HOME:-$HOME/.dsh}"
PROFILE="${DSH_PROFILE:-$DSH_HOME/profiles/desktop}"
PATCH="$PROFILE/cordis.patch.yml"
GATEWAY_CONFIG="${GATEWAY_CONFIG:-$HOME/.agentary/desktop/gateway.json}"
V1="http://127.0.0.1:18832/v1"

if [ ! -f "$PATCH" ]; then
  echo "profile patch not found: $PATCH" >&2
  exit 1
fi

if [ ! -f "$GATEWAY_CONFIG" ]; then
  echo "gateway config not found: $GATEWAY_CONFIG" >&2
  echo "run: aa-gateway migrate && aa-gateway serve" >&2
  exit 1
fi

MODELS="$(python3 - "$GATEWAY_CONFIG" <<'PY'
import json,sys
cfg=json.load(open(sys.argv[1]))
channels=['trae','raccoon','workbuddy','workbuddy-global','minimax']
rows=[]
for ch in channels:
    for m in cfg.get('providers',{}).get(ch,{}).get('enabledModels',[]):
        rows.append(f"{ch}/{m}")
print("\n".join(rows))
PY
)"

if [ -z "$MODELS" ]; then
  echo "no whitelisted models in gateway.json — check models in the desktop gateway page first" >&2
  exit 1
fi

cp "$PATCH" "$PATCH.bak-before-agentary-gateway-$(date +%Y%m%d-%H%M%S)"

python3 - "$PATCH" "$V1" "$MODELS" <<'PY'
import sys
patch, base, models = sys.argv[1], sys.argv[2], sys.argv[3].splitlines()
text = open(patch, encoding='utf-8').read()
if 'agentary-gateway' in text:
    print('agentary-gateway provider already present; nothing changed')
    raise SystemExit(0)

block = ["      agentary-gateway:",
         "        displayName: Agentary Gateway",
         "        api: openai-completions",
         f"        baseURL: {base}",
         "        apiKeyEnv: AGENTARY_GATEWAY_KEY",
         "        models:"]
for model in models:
    ch, rest = model.split('/', 1)
    block.append(f"          - id: {model}")
    block.append(f"            name: {rest}")
    block.append("            contextWindow: 262144")
    block.append("            reasoningEfforts:")
    block.append("              off: off")
    block.append("              low: low")
    block.append("              high: high")
if not block:
    raise SystemExit('no models')
insert = "\n".join(block) + "\n"

# Insert under llm-pi-ai.config.providers. The profile patch is a YAML list of
# plugin entries; find the `- id: llm-pi-ai` entry and its `providers:` line.
lines = text.splitlines(keepends=True)
out = []
in_llm = False
providers_indent = None
inserted = False
for line in lines:
    if line.startswith('- id: llm-pi-ai'):
        in_llm = True
        out.append(line)
        continue
    if in_llm and line.startswith('- id: '):
        in_llm = False
    if in_llm and not inserted:
        stripped = line.strip()
        if stripped == 'providers:':
            providers_indent = len(line) - len(line.lstrip())
            out.append(line)
            continue
        # The line right after `providers:` with an indent deeper than it
        # starts the provider map; insert our block before the first sibling
        # provider when we see it.
        if providers_indent is not None:
            indent = len(line) - len(line.lstrip())
            if stripped and indent == providers_indent + 2 and not stripped.startswith('#'):
                out.append(insert)
                inserted = True
    out.append(line)
if not inserted:
    # No existing providers map: append under the llm-pi-ai config.
    raise SystemExit('could not find llm-pi-ai.config.providers; edit the patch manually')
open(patch, 'w', encoding='utf-8').write(''.join(out))
print(f'inserted agentary-gateway with {len(models)} model(s)')
PY

echo "Done. Set the credential in the DSH credential store as AGENTARY_GATEWAY_KEY:"
echo "  apiKey from: python3 -c \"import json;print(json.load(open('$GATEWAY_CONFIG'))['apiKey'])\""
echo "Restart DSH to reload the profile."
