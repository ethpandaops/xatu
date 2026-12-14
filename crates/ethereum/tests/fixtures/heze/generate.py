"""Generates Heze SSZ fixtures from the consensus-specs pyspec at 02c6914d.

Mirrors the ssz_static reference-test generator (tests/core/pyspec/.../ssz_static/test_ssz_static.py):
random values from `random_value.get_random_ssz_object`, the `encode.encode` value, the SSZ
serialization and `hash_tree_root`. Run with `uv run python` from the consensus-specs checkout.
"""

import json
import sys
from pathlib import Path
from random import Random

import snappy

from eth_consensus_specs.debug import encode, random_value
from eth_consensus_specs.heze import mainnet as spec
from eth_consensus_specs.test.helpers.ssz import get_soft_list_length_limits
from eth_consensus_specs.utils.ssz.ssz_impl import serialize

OUT = Path(sys.argv[1])
OUT.mkdir(parents=True, exist_ok=True)
LIMITS = get_soft_list_length_limits(spec)


def random_object(typ, seed, mode=random_value.RandomizationMode.mode_random, max_list=4):
    rng = Random(seed)
    return random_value.get_random_ssz_object(rng, typ, 64, max_list, mode, False, list_length_limits=LIMITS)


def write(name, value):
    data = serialize(value)
    (OUT / f"{name}.ssz_snappy").write_bytes(snappy.compress(data))
    meta = {
        "root": "0x" + spec.hash_tree_root(value).hex(),
        "ssz_len": len(data),
        "value": encode.encode(value),
    }
    (OUT / f"{name}.json").write_text(json.dumps(meta, indent=1, sort_keys=True) + "\n")


def api_json(value):
    if isinstance(value, bool):
        return value
    if isinstance(value, int):
        return str(value)
    if isinstance(value, list):
        return [api_json(v) for v in value]
    if isinstance(value, dict):
        return {k: api_json(v) for k, v in value.items()}
    return value


def write_api(name, value):
    doc = {"version": "heze", "execution_optimistic": False, "finalized": False, "data": api_json(encode.encode(value))}
    (OUT / f"{name}.api.json").write_text(json.dumps(doc, indent=1) + "\n")


def nonempty_requests(seed):
    requests = random_object(spec.ExecutionRequests, seed)
    rng = Random(seed + 1)
    for field, typ in (
        ("validator_pq_registrations", spec.ValidatorPQRegistrationRequest),
        ("builder_pq_registrations", spec.BuilderPQRegistrationRequest),
    ):
        lst = getattr(requests, field)
        while len(lst) < 2:
            lst.append(random_object(typ, rng.randrange(1 << 30)))
    return requests


requests = nonempty_requests(1)
write("execution_requests", requests)

body = random_object(spec.BeaconBlockBody, 2)
body.parent_execution_requests = nonempty_requests(3)
while len(body.attestations) < 2:
    body.attestations.append(random_object(spec.Attestation, 4 + len(body.attestations)))
while len(body.payload_attestations) < 2:
    body.payload_attestations.append(random_object(spec.PayloadAttestation, 7 + len(body.payload_attestations)))
block = random_object(spec.BeaconBlock, 5)
block.body = body
signed = spec.SignedBeaconBlock(message=block, signature=random_object(spec.SignedBeaconBlock, 6).signature)
write("beacon_block_body", body)
write("signed_beacon_block", signed)
write_api("signed_beacon_block", signed)

envelope = random_object(spec.SignedExecutionPayloadEnvelope, 8)
envelope.message.execution_requests = nonempty_requests(9)
write("signed_execution_payload_envelope", envelope)
write_api("signed_execution_payload_envelope", envelope)

state = random_object(spec.BeaconState, 10, max_list=3)
for field in ("block_roots", "state_roots", "randao_mixes", "slashings", "proposer_lookahead", "ptc_window"):
    vec = getattr(state, field)
    for i in range(4, len(vec)):
        vec[i] = type(vec[i])()
for committee in (state.current_sync_committee, state.next_sync_committee):
    for i in range(4, len(committee.pubkeys)):
        committee.pubkeys[i] = type(committee.pubkeys[i])()
while len(state.validator_pq_registrations) < 2:
    state.validator_pq_registrations.append(random_object(spec.ValidatorPQRegistration, 11 + len(state.validator_pq_registrations)))
while len(state.builder_pq_registrations) < 2:
    state.builder_pq_registrations.append(random_object(spec.BuilderPQRegistration, 13 + len(state.builder_pq_registrations)))
data = serialize(state)
(OUT / "beacon_state.ssz_snappy").write_bytes(snappy.compress(data))
summary = {
    "root": "0x" + spec.hash_tree_root(state).hex(),
    "ssz_len": len(data),
    "value": {
        k: encode.encode(getattr(state, k))
        for k in (
            "slot",
            "latest_block_header",
            "finalized_checkpoint",
            "builders",
            "builder_pending_payments",
            "builder_pending_withdrawals",
            "execution_payload_availability",
            "validator_pq_registrations",
            "builder_pq_registrations",
        )
    },
}
summary["value"]["ptc_window"] = [encode.encode(c) for c in list(state.ptc_window)[:4]]
summary["value"]["ptc_window_len"] = len(state.ptc_window)
(OUT / "beacon_state.json").write_text(json.dumps(summary, indent=1, sort_keys=True) + "\n")
print("ok", sorted(p.name for p in OUT.iterdir()))
