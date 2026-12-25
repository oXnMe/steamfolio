#!/usr/bin/env bash
set -euo pipefail

TAG="${1:-}"
OUT="${2:-release-notes.md}"
CHANGELOG="${3:-CHANGELOG.md}"

if [[ -z "${TAG}" ]]; then
  echo "Usage: $0 <tag> [output_file] [changelog_file]" >&2
  exit 1
fi

python3 - "${TAG}" "${OUT}" "${CHANGELOG}" << 'PYEOF'
import re
import sys
from pathlib import Path

tag = sys.argv[1].strip()
out_path = Path(sys.argv[2])
changelog_path = Path(sys.argv[3])

if not changelog_path.is_file():
    out_path.write_text("", encoding="utf-8")
    sys.exit(0)

ver_no_v = tag[1:] if tag.lower().startswith("v") else tag
ver_with_v = f"v{ver_no_v}"
heading_re = re.compile(
    r"^##\s+\[?(?:" + re.escape(ver_with_v) + r"|" + re.escape(ver_no_v) + r")\]?(?:\s|$|-)",
    re.IGNORECASE,
)

lines = changelog_path.read_text(encoding="utf-8").splitlines()
captured = []
in_section = False
for line in lines:
    if not in_section:
        if heading_re.match(line):
            in_section = True
        continue
    if line.startswith("## "):
        break
    captured.append(line)

body = "\n".join(captured).strip()
if body:
    body += "\n"
out_path.write_text(body, encoding="utf-8")
PYEOF
