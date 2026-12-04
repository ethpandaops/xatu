"""Reject changes to published telemetry query field numbers."""

import argparse
import re
import subprocess
from pathlib import Path

MESSAGE = re.compile(r"(?ms)^message (\w+) \{\n(.*?)^\}")
FIELD = re.compile(r"(?m)^  (?:(?:optional|repeated) )?[.\w]+ (\w+) = (\d+)(?=[ ;])")


def fields(schema):
    return {
        name: {field: int(tag) for field, tag in FIELD.findall(body)}
        for name, body in MESSAGE.findall(schema)
    }


def violations(previous, current):
    before, after = fields(previous), fields(current)
    errors = []
    for name, old in before.items():
        new = after.get(name, {})
        for field, tag in old.items():
            if new.get(field) != tag:
                errors.append(f"{name}.{field}: published tag {tag}, current {new.get(field)}")
        owner = {tag: field for field, tag in old.items()}
        for field, tag in new.items():
            if tag in owner and owner[tag] != field:
                errors.append(f"{name}.{field}: tag {tag} belongs to {owner[tag]}")
    return errors


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base", required=True, help="base commit, independent of generated output")
    args = parser.parse_args()
    paths = subprocess.check_output(
        ["git", "ls-tree", "-r", "--name-only", args.base, "--", "pkg/proto/clickhouse"],
        text=True,
    ).splitlines()
    errors = []
    for path in paths:
        if not Path(path).match("otel_*.proto"):
            continue
        previous = subprocess.check_output(["git", "show", f"{args.base}:{path}"], text=True)
        current = Path(path).read_text() if Path(path).is_file() else ""
        errors.extend(f"{path}: {error}" for error in violations(previous, current))
    if errors:
        raise SystemExit("\n".join(errors))


if __name__ == "__main__":
    main()
