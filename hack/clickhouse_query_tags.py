"""Preserve published field numbers in generated ClickHouse query schemas."""

import argparse
import re
import subprocess
from pathlib import Path

SCHEMA_DIR = Path("pkg/proto/clickhouse")
MESSAGE = re.compile(r"(?ms)^(message (\w+) \{\n)(.*?)^(\})")
FIELD = re.compile(
    r"(?m)^( {2,4}(?:(?:optional|repeated) )?(?:map<[.\w]+,\s*[.\w]+>|[.\w]+)"
    r"\s+(\w+)\s*=\s*)(\d+)(?=[\s;\[])",
)
RESERVED_TAGS = range(19000, 20000)
MAX_TAG = (1 << 29) - 1


def field_tags(schema):
    return {
        name: {field: int(tag) for _, field, tag in FIELD.findall(body)}
        for _, name, body, _ in MESSAGE.findall(schema)
    }


def violations(previous, current):
    before, after = field_tags(previous), field_tags(current)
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


def stabilize(previous, generated):
    published = field_tags(previous)

    def rewrite(match):
        header, name, body, footer = match.groups()
        tags = published.get(name, {})
        if not tags:
            return match[0]
        occupied = set(tags.values())
        fields = FIELD.findall(body)
        for _, field, number in fields:
            tag = int(number)
            if field not in tags and 1 <= tag <= MAX_TAG and tag not in occupied and tag not in RESERVED_TAGS:
                tags[field] = tag
                occupied.add(tag)

        next_tag = max((tag for tag in occupied if tag < RESERVED_TAGS.start), default=0) + 1
        for _, field, _ in fields:
            if field in tags:
                continue
            while next_tag in occupied or next_tag in RESERVED_TAGS:
                next_tag = RESERVED_TAGS.stop if next_tag in RESERVED_TAGS else next_tag + 1
            if next_tag > MAX_TAG:
                raise ValueError(f"{name} ran out of protobuf field numbers")
            tags[field] = next_tag
            next_tag += 1

        body = FIELD.sub(lambda field: f"{field[1]}{tags[field[2]]}", body)
        return f"{header}{body}{footer}"

    return MESSAGE.sub(rewrite, generated)


def stabilize_directory(previous, generated):
    for path in sorted(generated.glob("*.proto")):
        previous_path = previous / path.name
        if previous_path.is_file():
            raw = path.read_text()
            stable = stabilize(previous_path.read_text(), raw)
            if stable != raw:
                path.write_text(stable)


def check_base(base):
    paths = subprocess.check_output(
        ["git", "ls-tree", "-rz", "--name-only", base, "--", str(SCHEMA_DIR)], text=True
    ).split("\0")
    errors = []
    for path in map(Path, paths):
        if path.suffix != ".proto":
            continue
        previous = subprocess.check_output(["git", "show", f"{base}:{path}"], text=True)
        current = path.read_text() if path.is_file() else ""
        errors.extend(f"{path}: {error}" for error in violations(previous, current))
    if errors:
        raise SystemExit("\n".join(errors))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    check = commands.add_parser("check", help="check a PR against published schemas")
    check.add_argument("--base", required=True, help="base Git revision")
    regenerate = commands.add_parser("stabilize", help="restore published field numbers")
    regenerate.add_argument("previous", type=Path)
    regenerate.add_argument("generated", type=Path)
    args = parser.parse_args()
    if args.command == "check":
        check_base(args.base)
    else:
        stabilize_directory(args.previous, args.generated)


if __name__ == "__main__":
    main()
