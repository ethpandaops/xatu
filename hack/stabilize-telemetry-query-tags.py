"""Keep existing wire tags when regenerating ClickHouse telemetry queries."""

import re
import sys
from pathlib import Path

MESSAGE = re.compile(r"(?ms)^message (\w+) \{\n(.*?)^\}")
FIELD = re.compile(r"(?m)^(  (?:(?:optional|repeated) )?[.\w]+ (\w+) = )(\d+)(?=[ ;])")


def stabilize(previous, generated):
    tags_by_message = {
        name: {field: int(tag) for _, field, tag in FIELD.findall(body)}
        for name, body in MESSAGE.findall(previous)
    }

    def message(match):
        name, body = match.groups()
        existing = tags_by_message.get(name, {})
        if not existing:
            return match[0]
        occupied = set(existing.values())
        fields = FIELD.findall(body)
        for _, field, number in fields:
            tag = int(number)
            if field not in existing and tag not in occupied:
                existing[field] = tag
                occupied.add(tag)

        next_tag = max((tag for tag in occupied if tag < 19000), default=0) + 1
        for _, field, _ in fields:
            if field not in existing:
                while next_tag in occupied:
                    next_tag += 1
                if next_tag >= 19000:
                    raise ValueError(f"{name} ran out of unreserved protobuf tags")
                existing[field] = next_tag
                occupied.add(next_tag)

        body = FIELD.sub(lambda m: f"{m[1]}{existing[m[2]]}", body)
        return f"message {name} {{\n{body}}}"

    return MESSAGE.sub(message, generated)


def main():
    previous, generated = (Path(arg) for arg in sys.argv[1:])
    for path in sorted(generated.glob("otel_*.proto")):
        schema = path.read_text()
        previous_path = previous / path.name
        if "string record_digest =" in schema and previous_path.is_file():
            path.write_text(stabilize(previous_path.read_text(), schema))


if __name__ == "__main__":
    main()
