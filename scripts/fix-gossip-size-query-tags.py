#!/usr/bin/env python3
"""Run after clickhouse-proto-gen, before buf generate, for size provenance.

The query generator uses database ordinals for tags. Preserve existing pagination
fields and keep size fields away from the raw timestamp fields in parallel PRs.
This is intentionally limited to the three affected query messages.
"""
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TABLES = {
    "beacon_block": (35, 36, 37),
    "aggregate_and_proof": (42, 43, 44),
    "execution_payload_envelope": (38, 39, 40),
}
SIZES = {"message_size_compressed": 1001, "message_size_uncompressed": 1002, "message_size_source": 1003}
for table, pagination in TABLES.items():
    path = ROOT / f"pkg/proto/clickhouse/libp2p_gossipsub_{table}.proto"
    source = path.read_text()
    numbers = SIZES | dict(zip(("page_size", "page_token", "order_by"), pagination))
    for field, number in numbers.items():
        source = re.sub(rf"(\b{field}\s*=\s*)\d+(;)", rf"\g<1>{number}\2", source)
    path.write_text(source)
