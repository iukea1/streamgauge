"""Checks the docs against the repo. Usage: python tests/docs/check.py <path to the gauge program>

- every link to a file or heading leads somewhere, and every page in docs/ is linked from the README
- every `gauge` command and option in the docs exists, and every one that exists is in docs/cli.md
- every CloudFormation parameter and Terraform variable is in the deployment guide
- the records that the demo writes fit spec/commit.schema.json
- every test that docs/testing.md names exists
"""

import json
import pathlib
import re
import subprocess
import sys
import tempfile

import jsonschema

REPO = pathlib.Path(__file__).resolve().parents[2]
GAUGE = pathlib.Path(sys.argv[1]).resolve() if len(sys.argv) == 2 else sys.exit(__doc__)
problems = []


def pages():
    skip = {"target", "dist", ".terraform", ".venv", "gauge-demo"}
    return [p for p in REPO.rglob("*.md") if not skip & set(p.relative_to(REPO).parts)]


def headings(text):
    text = re.sub(r"```.*?```", "", text, flags=re.S)
    found = re.findall(r"^#+ (.+)$", text, flags=re.M)
    return {re.sub(r"[^\w\- ]", "", h.lower()).strip().replace(" ", "-") for h in found}


# ---- links ----
linked = set()
for page in pages():
    text = page.read_text()
    targets = re.findall(r"\]\(([^)\s]+)\)", re.sub(r"```.*?```", "", text, flags=re.S)) + re.findall(r'<img src="([^"]+)"', text)
    for target in targets:
        if re.match(r"(https?|mailto):", target):
            continue
        path, _, anchor = target.partition("#")
        file = (page.parent / path).resolve() if path else page
        if not file.exists():
            problems.append(f"{page.relative_to(REPO)}: no such file: {target}")
        elif anchor and anchor not in headings(file.read_text()):
            problems.append(f"{page.relative_to(REPO)}: no such heading: {target}")
        elif page.name == "README.md" and page.parent == REPO:
            linked.add(file)
for page in (REPO / "docs").glob("*.md"):
    if page.resolve() not in linked:
        problems.append(f"README.md does not link to docs/{page.name}")


# ---- commands ----
def help_of(*command):
    text = subprocess.run([GAUGE, *command, "--help"], capture_output=True, text=True, check=True).stdout
    return text, set(re.findall(r"--[a-z]+", text)) - {"--help", "--version"}


top, everywhere = help_of()
commands = {c: help_of(c)[1] for c in re.findall(r"^  ([a-z]+)  ", top, flags=re.M) if c != "help"}
for page in pages():
    if page.name == "roadmap.md":
        continue  # names commands that do not exist yet
    code = re.findall(r"```(?:console|text)\n(.*?)```", page.read_text(), flags=re.S) + re.findall(r"`(gauge [^`]+)`", page.read_text())
    for block in code:
        for line in re.findall(r"^\s*(?:\$ )?(gauge(?:\\\n|[^\n])*)", block, flags=re.M):
            words = re.sub(r"\s#.*", "", line).split()
            options = {w for w in words if re.fullmatch(r"--[a-z]+", w)}
            used = [w for w in words[1:] if w in commands]
            allowed = everywhere.union(*(commands[c] for c in used))
            if options - allowed:
                problems.append(f"{page.relative_to(REPO)}: no option {options - allowed} in: {line.strip()}")
            if not used and "<command>" not in line and re.match(r"gauge [a-z]+\b", line):
                problems.append(f"{page.relative_to(REPO)}: no such command: {line.strip()}")
cli = (REPO / "docs/cli.md").read_text()
for name in list(commands) + sorted(everywhere.union(*commands.values())):
    if not re.search(rf"`[^`]*{re.escape(name)}\b[^`]*`", cli):
        problems.append(f"docs/cli.md does not mention {name}")

# ---- deployment ----
guide = (REPO / "docs/deploy-aws.md").read_text()
template = (REPO / "deploy/cloudformation/streamgauge.yaml").read_text()
parameters = re.findall(r"^  ([A-Z]\w+):$", template.split("\nParameters:\n")[1].split("\nConditions:")[0], flags=re.M)
variables = re.findall(r'^variable "(\w+)"', (REPO / "deploy/terraform/variables.tf").read_text(), flags=re.M)
for name in parameters + variables:
    if f"`{name}`" not in guide:
        problems.append(f"docs/deploy-aws.md does not mention {name}")

# ---- records ----
schema = json.loads((REPO / "spec/commit.schema.json").read_text())
validator = jsonschema.Draft202012Validator(schema, format_checker=jsonschema.FormatChecker())
with tempfile.TemporaryDirectory() as folder:
    demo = pathlib.Path(folder) / "demo"
    subprocess.run([GAUGE, "demo", "--dir", demo], check=True, capture_output=True)
    records = list((demo / "ledger/commits").rglob("*.json"))
    for record in records:
        for error in validator.iter_errors(json.loads(record.read_text())):
            problems.append(f"{record.name}: {error.json_path}: {error.message}")

# ---- tests ----
code = "".join(p.read_text() for p in (REPO / "crates").rglob("*.rs"))
for name in re.findall(r"`([a-z]+(?:_[a-z]+){3,})`", (REPO / "docs/testing.md").read_text() + (REPO / "docs/three-answers.md").read_text()):
    if f"fn {name}(" not in code:
        problems.append(f"the docs name a test that does not exist: {name}")

print("\n".join(problems) or f"docs are in step: {len(pages())} pages, {len(commands)} commands, {len(records)} records")
sys.exit(bool(problems))
