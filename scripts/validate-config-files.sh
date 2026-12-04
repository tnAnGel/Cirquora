#!/usr/bin/env bash
# Validates YAML files (workflows, templates, deploy examples, OpenAPI) and lints the OpenAPI document.
# Requires python3 with PyYAML; the OpenAPI lint step needs network access for npx (skipped with SKIP_OPENAPI_LINT=1).
set -euo pipefail
cd "$(dirname "$0")/.."

python3 - <<'PY'
import glob, sys
try:
    import yaml
except ImportError:
    sys.exit("PyYAML is required: pip install pyyaml")
files = glob.glob(".github/**/*.yml", recursive=True) + glob.glob("deploy/*.yml") + ["docs/openapi.yaml"]
for f in sorted(files):
    yaml.safe_load(open(f))
    print("yaml ok:", f)
PY

if [ "${SKIP_OPENAPI_LINT:-0}" != "1" ]; then
  npx --yes @redocly/cli@1 lint docs/openapi.yaml
fi
