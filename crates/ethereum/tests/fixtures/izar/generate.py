"""Generates Izar block, envelope and state fixtures from the consensus-specs pyspec at 3da78e0f, which is v1.7.5 with
the Orbit measurements preset.

Every execution request list holds two requests and every operation list holds one or two operations. Run
with `uv run python generate.py <out>` from a consensus-specs checkout after generating the specs.
"""

import json
import sys
from pathlib import Path
from random import Random

import snappy

from eth_consensus_specs.debug import encode, random_value
from eth_consensus_specs.izar import mainnet as spec
from eth_consensus_specs.utils.ssz.ssz_impl import serialize

OUT = Path(sys.argv[1])
OUT.mkdir(parents=True, exist_ok=True)
rng = Random(172)


def random_object(typ, max_list=2):
    return random_value.get_random_ssz_object(
        rng, typ, 64, max_list, random_value.RandomizationMode.mode_random, False
    )


def fill(items, typ, count):
    while len(items) < count:
        items.append(random_object(typ))


def requests():
    r = random_object(spec.ExecutionRequests)
    fill(r.deposits, spec.DepositRequest, 2)
    fill(r.withdrawals, spec.WithdrawalRequest, 2)
    fill(r.consolidations, spec.ConsolidationRequest, 2)
    fill(r.legacy_builder_deposits, spec.LegacyBuilderDepositRequest, 2)
    fill(r.builder_exits, spec.BuilderExitRequest, 2)
    fill(r.validator_pq_registrations, spec.ValidatorPQRegistrationRequest, 2)
    fill(r.builder_pq_registrations, spec.BuilderPQRegistrationRequest, 2)
    fill(r.validator_deposits, spec.ValidatorDepositRequest, 2)
    fill(r.builder_deposits, spec.BuilderDepositRequest, 2)
    return r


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


def write(name, value, roots):
    (OUT / f"{name}.ssz_snappy").write_bytes(snappy.compress(serialize(value)))
    doc = {"version": "izar", "execution_optimistic": False, "finalized": False, "data": api_json(encode.encode(value))}
    (OUT / f"{name}.api.json").write_text(json.dumps(doc) + "\n")
    (OUT / f"{name}.roots.json").write_text(json.dumps({k: "0x" + v.hex() for k, v in roots.items()}, indent=1) + "\n")


block = random_object(spec.SignedBeaconBlock)
body = block.message.body
fill(body.attestations, spec.Attestation, 2)
for attestation in body.attestations:
    fill(attestation.signature, spec.XMSSSignature, 2)
fill(body.attester_slashings, spec.AttesterSlashing, 1)
fill(body.proposer_slashings, spec.ProposerSlashing, 1)
body.parent_execution_requests = requests()
write(
    "signed_beacon_block",
    block,
    {
        "block": spec.hash_tree_root(block.message),
        "body": spec.hash_tree_root(body),
        "parent_execution_requests": spec.hash_tree_root(body.parent_execution_requests),
    },
)

envelope = random_object(spec.SignedExecutionPayloadEnvelope)
envelope.message.execution_requests = requests()
write(
    "signed_execution_payload_envelope",
    envelope,
    {
        "message": spec.hash_tree_root(envelope.message),
        "execution_requests": spec.hash_tree_root(envelope.message.execution_requests),
    },
)

rng = Random(173)
state = spec.BeaconState()
for name in ("slot", "latest_block_header", "finalized_checkpoint", "core_entry_balance"):
    setattr(state, name, random_object(type(getattr(state, name))))
fill(state.validators, spec.Validator, 4)
fill(state.builders, spec.Builder, 2)
fill(state.pending_validator_deposits, spec.PendingValidatorDeposit, 2)
for i in range(len(state.validators)):
    state.balances.append(32_000_000_000 + i)
for i in range(len(state.attesting_sets)):
    state.attesting_sets[i] = spec.AttestingSet(
        epoch=100 + i, core=[1 + i % 2, 3], orbit=[0], orbit_candidate_count=2 + i
    )
write("beacon_state", state, {"state": spec.hash_tree_root(state)})
(OUT / "beacon_state.api.json").unlink()
