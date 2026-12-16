#!/usr/bin/env python3
"""Check the Claude Code / Codex plugin files without any third-party package.

    python3 scripts/check-plugin.py

Checks that the manifests parse and agree, that every skill has a SKILL.md
with a `name` matching its folder and a `description`, and that every command
has a description. `claude plugin validate .` is the full check; this one runs
in CI without the claude CLI.
"""

import json
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EXPECTED_SKILLS = {"sigc-research", "sigc-write", "sigc-review"}
errors = []


def load(rel):
    try:
        with open(os.path.join(ROOT, rel), encoding="utf-8") as f:
            return json.load(f)
    except (OSError, ValueError) as e:
        errors.append(f"{rel}: {e}")
        return {}


def frontmatter(rel):
    with open(os.path.join(ROOT, rel), encoding="utf-8") as f:
        text = f.read()
    m = re.match(r"---\n(.*?)\n---\n(.*)", text, re.S)
    if not m:
        errors.append(f"{rel}: no YAML frontmatter")
        return {}, ""
    fields = {}
    for line in m.group(1).splitlines():
        key, sep, value = line.partition(":")
        if sep and not line.startswith(" "):
            fields[key.strip()] = value.strip()
    return fields, m.group(2)


plugin = load(".claude-plugin/plugin.json")
market = load(".claude-plugin/marketplace.json")
mcp = load(".mcp.json")

name = plugin.get("name")
if not name or not re.fullmatch(r"[a-z0-9][a-z0-9-]*", name):
    errors.append(f"plugin.json: name {name!r} is not kebab-case")
for field in ("name", "owner", "plugins"):
    if field not in market:
        errors.append(f"marketplace.json: missing {field}")
entries = [p for p in market.get("plugins", []) if p.get("name") == name]
if len(entries) != 1:
    errors.append(f"marketplace.json: expected one entry named {name!r}")
elif entries[0].get("source") not in ("./", "."):
    errors.append("marketplace.json: the sigc entry's source should be the repository root, \"./\"")

server = mcp.get("mcpServers", {}).get("sigc")
if not server:
    errors.append(".mcp.json: no mcpServers.sigc entry")
elif "sigc" not in " ".join([server.get("command", "")] + server.get("args", [])):
    errors.append(".mcp.json: the sigc server does not run sigc")

skills_dir = os.path.join(ROOT, "skills")
found = set(os.listdir(skills_dir)) if os.path.isdir(skills_dir) else set()
for missing in sorted(EXPECTED_SKILLS - found):
    errors.append(f"skills/{missing}/SKILL.md is missing")
for skill in sorted(found):
    rel = f"skills/{skill}/SKILL.md"
    if not os.path.isfile(os.path.join(ROOT, rel)):
        errors.append(f"{rel} is missing")
        continue
    fields, body = frontmatter(rel)
    if fields.get("name") != skill:
        errors.append(f"{rel}: name {fields.get('name')!r} does not match its folder")
    if not fields.get("description"):
        errors.append(f"{rel}: no description")
    if len(body.splitlines()) > 150:
        errors.append(f"{rel}: over 150 lines; point to the references instead of copying them")

commands_dir = os.path.join(ROOT, "commands")
for cmd in sorted(os.listdir(commands_dir)) if os.path.isdir(commands_dir) else []:
    if cmd.endswith(".md") and not frontmatter(f"commands/{cmd}")[0].get("description"):
        errors.append(f"commands/{cmd}: no description")

if errors:
    print("\n".join("FAIL " + e for e in errors))
    sys.exit(1)
print(f"ok   plugin {name}: {len(found)} skills, manifests and .mcp.json parse")
