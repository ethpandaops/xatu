package infra

import (
	"encoding/json"
	"fmt"
	"math"
	"slices"
	"strconv"
	"unicode/utf8"

	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
)

func checkNetworkContextContractVersion(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if s != "brakebear.network/0.1" {
		return fmt.Errorf("unexpected constant")
	}

	return nil
}

func checkNetworkContextNetworkName(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if utf8.RuneCountInString(s) < 1 || utf8.RuneCountInString(s) > 128 {
		return fmt.Errorf("string length")
	}

	return nil
}

func checkNetworkContextNetworkGenesisValidatorsRootVariant0(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !pattern("^0x[0-9a-f]{64}$").MatchString(s) {
		return fmt.Errorf("string pattern")
	}

	return nil
}

func checkNetworkContextNetworkGenesisValidatorsRootVariant1Missing(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"unknown"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextNetworkGenesisValidatorsRootVariant1(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"missing"}, []string{"missing"}); err != nil {
		return err
	}

	if value, present := m["missing"]; present {
		if err := checkNetworkContextNetworkGenesisValidatorsRootVariant1Missing(value); err != nil {
			return fmt.Errorf("missing: %w", err)
		}
	}

	return nil
}

func checkNetworkContextNetworkGenesisValidatorsRoot(v any) error {
	return oneOf(v, checkNetworkContextNetworkGenesisValidatorsRootVariant0, checkNetworkContextNetworkGenesisValidatorsRootVariant1)
}

func checkNetworkContextNetwork(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"name", "genesis_validators_root"}, []string{"name", "genesis_validators_root"}); err != nil {
		return err
	}

	if value, present := m["name"]; present {
		if err := checkNetworkContextNetworkName(value); err != nil {
			return fmt.Errorf("name: %w", err)
		}
	}

	if value, present := m["genesis_validators_root"]; present {
		if err := checkNetworkContextNetworkGenesisValidatorsRoot(value); err != nil {
			return fmt.Errorf("genesis_validators_root: %w", err)
		}
	}

	return nil
}

func checkNetworkContextHostId(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if utf8.RuneCountInString(s) < 1 || utf8.RuneCountInString(s) > 256 {
		return fmt.Errorf("string length")
	}

	return nil
}

func checkUuid(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !otlp.IsUUID(s) {
		return fmt.Errorf("invalid UUID")
	}

	return nil
}

func checkNetworkContextHostProviderVariant0(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if utf8.RuneCountInString(s) < 1 || utf8.RuneCountInString(s) > 64 {
		return fmt.Errorf("string length")
	}

	return nil
}

func checkNetworkContextHostProvider(v any) error {
	return oneOf(v, checkNetworkContextHostProviderVariant0, checkNetworkContextNetworkGenesisValidatorsRootVariant1)
}

func checkNetworkContextHostInstanceId(v any) error {
	return oneOf(v, checkNetworkContextNetworkName, checkNetworkContextNetworkGenesisValidatorsRootVariant1)
}

func checkNetworkContextHostCapStatus(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"declared", "unknown"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextHostProviderCapsItemDirection(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"upload", "download", "combined"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkUint64(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !pattern("^(0|[1-9][0-9]{0,19})$").MatchString(s) {
		return fmt.Errorf("string pattern")
	}

	if _, err := strconv.ParseUint(s, 10, 64); err != nil {
		return fmt.Errorf("decimal bounds")
	}

	return nil
}

func checkNetworkContextHostProviderCapsItemMeaning(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"advertised_maximum", "guaranteed_minimum", "configured_limit", "measured_path_capacity"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextHostProviderCapsItemScope(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"instance", "host", "project", "path", "unknown"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextHostProviderCapsItemSourceRef(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if utf8.RuneCountInString(s) < 1 || utf8.RuneCountInString(s) > 512 {
		return fmt.Errorf("string length")
	}

	return nil
}

func checkNs(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !pattern("^(0|[1-9][0-9]{0,18})$").MatchString(s) {
		return fmt.Errorf("string pattern")
	}

	if u, err := strconv.ParseUint(s, 10, 64); err != nil || u > math.MaxInt64 {
		return fmt.Errorf("decimal bounds")
	}

	return nil
}

func checkNetworkContextHostProviderCapsItemValidFromUnixNs(v any) error {
	return oneOf(v, checkNs, checkNetworkContextNetworkGenesisValidatorsRootVariant1)
}

func checkProviderCap(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"direction", "bps", "meaning", "scope", "source_ref", "verified_unix_ns", "valid_from_unix_ns", "valid_until_unix_ns"}, []string{"direction", "bps", "meaning", "scope", "source_ref", "verified_unix_ns", "valid_from_unix_ns", "valid_until_unix_ns"}); err != nil {
		return err
	}

	if value, present := m["direction"]; present {
		if err := checkNetworkContextHostProviderCapsItemDirection(value); err != nil {
			return fmt.Errorf("direction: %w", err)
		}
	}

	if value, present := m["bps"]; present {
		if err := checkUint64(value); err != nil {
			return fmt.Errorf("bps: %w", err)
		}
	}

	if value, present := m["meaning"]; present {
		if err := checkNetworkContextHostProviderCapsItemMeaning(value); err != nil {
			return fmt.Errorf("meaning: %w", err)
		}
	}

	if value, present := m["scope"]; present {
		if err := checkNetworkContextHostProviderCapsItemScope(value); err != nil {
			return fmt.Errorf("scope: %w", err)
		}
	}

	if value, present := m["source_ref"]; present {
		if err := checkNetworkContextHostProviderCapsItemSourceRef(value); err != nil {
			return fmt.Errorf("source_ref: %w", err)
		}
	}

	if value, present := m["verified_unix_ns"]; present {
		if err := checkNs(value); err != nil {
			return fmt.Errorf("verified_unix_ns: %w", err)
		}
	}

	if value, present := m["valid_from_unix_ns"]; present {
		if err := checkNetworkContextHostProviderCapsItemValidFromUnixNs(value); err != nil {
			return fmt.Errorf("valid_from_unix_ns: %w", err)
		}
	}

	if value, present := m["valid_until_unix_ns"]; present {
		if err := checkNetworkContextHostProviderCapsItemValidFromUnixNs(value); err != nil {
			return fmt.Errorf("valid_until_unix_ns: %w", err)
		}
	}

	return nil
}

func checkNetworkContextHostProviderCaps(v any) error {
	a, ok := v.([]any)
	if !ok {
		return fmt.Errorf("expected array")
	}

	if len(a) > 8 {
		return fmt.Errorf("array length")
	}

	for i, value := range a {
		if err := checkProviderCap(value); err != nil {
			return fmt.Errorf("item %d: %w", i, err)
		}
	}

	return nil
}

func checkNetworkContextHost(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"id", "boot_id", "provider", "region", "instance_id", "instance_type", "cap_status", "provider_caps"}, []string{"id", "boot_id", "provider", "region", "instance_id", "instance_type", "cap_status", "provider_caps"}); err != nil {
		return err
	}

	if value, present := m["id"]; present {
		if err := checkNetworkContextHostId(value); err != nil {
			return fmt.Errorf("id: %w", err)
		}
	}

	if value, present := m["boot_id"]; present {
		if err := checkUuid(value); err != nil {
			return fmt.Errorf("boot_id: %w", err)
		}
	}

	if value, present := m["provider"]; present {
		if err := checkNetworkContextHostProvider(value); err != nil {
			return fmt.Errorf("provider: %w", err)
		}
	}

	if value, present := m["region"]; present {
		if err := checkNetworkContextHostProvider(value); err != nil {
			return fmt.Errorf("region: %w", err)
		}
	}

	if value, present := m["instance_id"]; present {
		if err := checkNetworkContextHostInstanceId(value); err != nil {
			return fmt.Errorf("instance_id: %w", err)
		}
	}

	if value, present := m["instance_type"]; present {
		if err := checkNetworkContextHostInstanceId(value); err != nil {
			return fmt.Errorf("instance_type: %w", err)
		}
	}

	if value, present := m["cap_status"]; present {
		if err := checkNetworkContextHostCapStatus(value); err != nil {
			return fmt.Errorf("cap_status: %w", err)
		}
	}

	if value, present := m["provider_caps"]; present {
		if err := checkNetworkContextHostProviderCaps(value); err != nil {
			return fmt.Errorf("provider_caps: %w", err)
		}
	}

	return nil
}

func checkNetworkContextDeploymentRef(v any) error {
	return oneOf(v, checkNetworkContextHostProviderCapsItemSourceRef, checkNetworkContextNetworkGenesisValidatorsRootVariant1)
}

func checkNetworkContextMode(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"collect_only", "shape_and_collect"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextCollectorContainerIdVariant0(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !pattern("^[0-9a-f]{64}$").MatchString(s) {
		return fmt.Errorf("string pattern")
	}

	return nil
}

func checkNetworkContextCollectorContainerIdVariant1Missing(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"unknown", "not_applicable"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextCollectorContainerIdVariant1(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"missing"}, []string{"missing"}); err != nil {
		return err
	}

	if value, present := m["missing"]; present {
		if err := checkNetworkContextCollectorContainerIdVariant1Missing(value); err != nil {
			return fmt.Errorf("missing: %w", err)
		}
	}

	return nil
}

func checkNetworkContextCollectorContainerId(v any) error {
	return oneOf(v, checkNetworkContextCollectorContainerIdVariant0, checkNetworkContextCollectorContainerIdVariant1)
}

func checkNetworkContextCollectorImageImageConfigDigestVariant0(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !pattern("^sha256:[0-9a-f]{64}$").MatchString(s) {
		return fmt.Errorf("string pattern")
	}

	return nil
}

func checkNetworkContextCollectorImageImageConfigDigest(v any) error {
	return oneOf(v, checkNetworkContextCollectorImageImageConfigDigestVariant0, checkNetworkContextNetworkGenesisValidatorsRootVariant1)
}

func checkNetworkContextCollectorImageRepoDigestsItemKind(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"index", "manifest", "unknown"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextCollectorImageRepoDigestsItem(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"reference", "digest", "kind"}, []string{"reference", "digest", "kind"}); err != nil {
		return err
	}

	if value, present := m["reference"]; present {
		if err := checkNetworkContextHostProviderCapsItemSourceRef(value); err != nil {
			return fmt.Errorf("reference: %w", err)
		}
	}

	if value, present := m["digest"]; present {
		if err := checkNetworkContextCollectorImageImageConfigDigestVariant0(value); err != nil {
			return fmt.Errorf("digest: %w", err)
		}
	}

	if value, present := m["kind"]; present {
		if err := checkNetworkContextCollectorImageRepoDigestsItemKind(value); err != nil {
			return fmt.Errorf("kind: %w", err)
		}
	}

	return nil
}

func checkNetworkContextCollectorImageRepoDigests(v any) error {
	a, ok := v.([]any)
	if !ok {
		return fmt.Errorf("expected array")
	}

	if len(a) > 8 {
		return fmt.Errorf("array length")
	}

	for i, value := range a {
		if err := checkNetworkContextCollectorImageRepoDigestsItem(value); err != nil {
			return fmt.Errorf("item %d: %w", i, err)
		}
	}

	return nil
}

func checkNetworkContextCollectorImageRepoDigestsStatus(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"observed", "unavailable"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextCollectorImageArchitectureVariant0(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if utf8.RuneCountInString(s) < 1 || utf8.RuneCountInString(s) > 32 {
		return fmt.Errorf("string length")
	}

	return nil
}

func checkNetworkContextCollectorImageArchitecture(v any) error {
	return oneOf(v, checkNetworkContextCollectorImageArchitectureVariant0, checkNetworkContextNetworkGenesisValidatorsRootVariant1)
}

func checkImage(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"requested_ref", "image_config_digest", "repo_digests", "repo_digests_status", "architecture", "source_revision"}, []string{"requested_ref", "image_config_digest", "repo_digests", "repo_digests_status", "architecture", "source_revision"}); err != nil {
		return err
	}

	if value, present := m["requested_ref"]; present {
		if err := checkNetworkContextDeploymentRef(value); err != nil {
			return fmt.Errorf("requested_ref: %w", err)
		}
	}

	if value, present := m["image_config_digest"]; present {
		if err := checkNetworkContextCollectorImageImageConfigDigest(value); err != nil {
			return fmt.Errorf("image_config_digest: %w", err)
		}
	}

	if value, present := m["repo_digests"]; present {
		if err := checkNetworkContextCollectorImageRepoDigests(value); err != nil {
			return fmt.Errorf("repo_digests: %w", err)
		}
	}

	if value, present := m["repo_digests_status"]; present {
		if err := checkNetworkContextCollectorImageRepoDigestsStatus(value); err != nil {
			return fmt.Errorf("repo_digests_status: %w", err)
		}
	}

	if value, present := m["architecture"]; present {
		if err := checkNetworkContextCollectorImageArchitecture(value); err != nil {
			return fmt.Errorf("architecture: %w", err)
		}
	}

	if value, present := m["source_revision"]; present {
		if err := checkNetworkContextHostInstanceId(value); err != nil {
			return fmt.Errorf("source_revision: %w", err)
		}
	}

	return nil
}

func checkPoint(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"unix_ns", "mono_ns", "pair_span_ns"}, []string{"unix_ns", "mono_ns", "pair_span_ns"}); err != nil {
		return err
	}

	if value, present := m["unix_ns"]; present {
		if err := checkNs(value); err != nil {
			return fmt.Errorf("unix_ns: %w", err)
		}
	}

	if value, present := m["mono_ns"]; present {
		if err := checkNs(value); err != nil {
			return fmt.Errorf("mono_ns: %w", err)
		}
	}

	if value, present := m["pair_span_ns"]; present {
		if err := checkNs(value); err != nil {
			return fmt.Errorf("pair_span_ns: %w", err)
		}
	}

	return nil
}

func checkNetworkContextPreviousContextIdVariant1Missing(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"not_applicable"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextPreviousContextIdVariant1(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"missing"}, []string{"missing"}); err != nil {
		return err
	}

	if value, present := m["missing"]; present {
		if err := checkNetworkContextPreviousContextIdVariant1Missing(value); err != nil {
			return fmt.Errorf("missing: %w", err)
		}
	}

	return nil
}

func checkNetworkContextPreviousContextId(v any) error {
	return oneOf(v, checkNetworkContextNetworkName, checkNetworkContextPreviousContextIdVariant1)
}

func checkNetworkContextClockMonotonicOrigin(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if s != "process-start" {
		return fmt.Errorf("unexpected constant")
	}

	return nil
}

func checkNetworkContextClockStepToleranceNs(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if s != "1000000" {
		return fmt.Errorf("unexpected constant")
	}

	return nil
}

func checkNetworkContextClock(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"source_process_id", "monotonic_origin", "monotonic_resolution_ns", "wall_resolution_ns", "step_tolerance_ns"}, []string{"source_process_id", "monotonic_origin", "monotonic_resolution_ns", "wall_resolution_ns", "step_tolerance_ns"}); err != nil {
		return err
	}

	if value, present := m["source_process_id"]; present {
		if err := checkUuid(value); err != nil {
			return fmt.Errorf("source_process_id: %w", err)
		}
	}

	if value, present := m["monotonic_origin"]; present {
		if err := checkNetworkContextClockMonotonicOrigin(value); err != nil {
			return fmt.Errorf("monotonic_origin: %w", err)
		}
	}

	if value, present := m["monotonic_resolution_ns"]; present {
		if err := checkNs(value); err != nil {
			return fmt.Errorf("monotonic_resolution_ns: %w", err)
		}
	}

	if value, present := m["wall_resolution_ns"]; present {
		if err := checkNs(value); err != nil {
			return fmt.Errorf("wall_resolution_ns: %w", err)
		}
	}

	if value, present := m["step_tolerance_ns"]; present {
		if err := checkNetworkContextClockStepToleranceNs(value); err != nil {
			return fmt.Errorf("step_tolerance_ns: %w", err)
		}
	}

	return nil
}

func checkNetworkContextScheduleIntervalNs(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if s != "100000000" {
		return fmt.Errorf("unexpected constant")
	}

	return nil
}

func checkNetworkContextScheduleBatchIntervalNs(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if s != "1000000000" {
		return fmt.Errorf("unexpected constant")
	}

	return nil
}

func checkNetworkContextSchedule(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"interval_ns", "batch_interval_ns", "reconcile_interval_ns"}, []string{"interval_ns", "batch_interval_ns", "reconcile_interval_ns"}); err != nil {
		return err
	}

	if value, present := m["interval_ns"]; present {
		if err := checkNetworkContextScheduleIntervalNs(value); err != nil {
			return fmt.Errorf("interval_ns: %w", err)
		}
	}

	if value, present := m["batch_interval_ns"]; present {
		if err := checkNetworkContextScheduleBatchIntervalNs(value); err != nil {
			return fmt.Errorf("batch_interval_ns: %w", err)
		}
	}

	if value, present := m["reconcile_interval_ns"]; present {
		if err := checkNs(value); err != nil {
			return fmt.Errorf("reconcile_interval_ns: %w", err)
		}
	}

	return nil
}

func checkNetworkContextCoverageNamespaceDiscovery(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"complete", "partial", "unavailable"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextCoverageChangeMonitor(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"available", "unavailable"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextCoverageExcludedSources(v any) error {
	n, ok := v.(json.Number)
	if !ok {
		return fmt.Errorf("expected OTLP integer")
	}

	u, err := strconv.ParseUint(string(n), 10, 64)
	if err != nil {
		return err
	}

	if u > 4294967295 {
		return fmt.Errorf("integer bounds")
	}

	return nil
}

func checkNetworkContextCoverageExclusionReason(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"none", "source_limit", "unsupported", "permission", "multiple"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextCoverage(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"namespace_discovery", "host_uplink_discovery", "tc_configuration", "change_monitor", "excluded_sources", "exclusion_reason"}, []string{"namespace_discovery", "host_uplink_discovery", "tc_configuration", "change_monitor", "excluded_sources", "exclusion_reason"}); err != nil {
		return err
	}

	if value, present := m["namespace_discovery"]; present {
		if err := checkNetworkContextCoverageNamespaceDiscovery(value); err != nil {
			return fmt.Errorf("namespace_discovery: %w", err)
		}
	}

	if value, present := m["host_uplink_discovery"]; present {
		if err := checkNetworkContextCoverageNamespaceDiscovery(value); err != nil {
			return fmt.Errorf("host_uplink_discovery: %w", err)
		}
	}

	if value, present := m["tc_configuration"]; present {
		if err := checkNetworkContextCoverageNamespaceDiscovery(value); err != nil {
			return fmt.Errorf("tc_configuration: %w", err)
		}
	}

	if value, present := m["change_monitor"]; present {
		if err := checkNetworkContextCoverageChangeMonitor(value); err != nil {
			return fmt.Errorf("change_monitor: %w", err)
		}
	}

	if value, present := m["excluded_sources"]; present {
		if err := checkNetworkContextCoverageExcludedSources(value); err != nil {
			return fmt.Errorf("excluded_sources: %w", err)
		}
	}

	if value, present := m["exclusion_reason"]; present {
		if err := checkNetworkContextCoverageExclusionReason(value); err != nil {
			return fmt.Errorf("exclusion_reason: %w", err)
		}
	}

	return nil
}

func checkNetworkContextContainersItemNetworkMode(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"bridge", "host", "shared_container", "none", "other"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextContainersItemNamespaceId(v any) error {
	return oneOf(v, checkNetworkContextNetworkName, checkNetworkContextNetworkGenesisValidatorsRootVariant1)
}

func checkContainer(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"id", "name", "started_unix_ns", "network_mode", "namespace_id", "image"}, []string{"id", "name", "started_unix_ns", "network_mode", "namespace_id", "image"}); err != nil {
		return err
	}

	if value, present := m["id"]; present {
		if err := checkNetworkContextCollectorContainerIdVariant0(value); err != nil {
			return fmt.Errorf("id: %w", err)
		}
	}

	if value, present := m["name"]; present {
		if err := checkNetworkContextNetworkName(value); err != nil {
			return fmt.Errorf("name: %w", err)
		}
	}

	if value, present := m["started_unix_ns"]; present {
		if err := checkNs(value); err != nil {
			return fmt.Errorf("started_unix_ns: %w", err)
		}
	}

	if value, present := m["network_mode"]; present {
		if err := checkNetworkContextContainersItemNetworkMode(value); err != nil {
			return fmt.Errorf("network_mode: %w", err)
		}
	}

	if value, present := m["namespace_id"]; present {
		if err := checkNetworkContextContainersItemNamespaceId(value); err != nil {
			return fmt.Errorf("namespace_id: %w", err)
		}
	}

	if value, present := m["image"]; present {
		if err := checkImage(value); err != nil {
			return fmt.Errorf("image: %w", err)
		}
	}

	return nil
}

func checkNetworkContextContainers(v any) error {
	a, ok := v.([]any)
	if !ok {
		return fmt.Errorf("expected array")
	}

	if len(a) > 32 {
		return fmt.Errorf("array length")
	}

	for i, value := range a {
		if err := checkContainer(value); err != nil {
			return fmt.Errorf("item %d: %w", i, err)
		}
	}

	return nil
}

func checkNetworkContextServicesItemRole(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"beacon", "execution", "validator", "observer"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextServicesItemSelectionKind(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"exact_name", "container_id", "labels_all"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextServicesItemSelection(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"kind", "reference"}, []string{"kind", "reference"}); err != nil {
		return err
	}

	if value, present := m["kind"]; present {
		if err := checkNetworkContextServicesItemSelectionKind(value); err != nil {
			return fmt.Errorf("kind: %w", err)
		}
	}

	if value, present := m["reference"]; present {
		if err := checkNetworkContextHostId(value); err != nil {
			return fmt.Errorf("reference: %w", err)
		}
	}

	return nil
}

func checkNetworkContextServicesItemResolution(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"resolved", "absent", "ambiguous", "unavailable"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextServicesItemContainerIds(v any) error {
	a, ok := v.([]any)
	if !ok {
		return fmt.Errorf("expected array")
	}

	if len(a) > 8 {
		return fmt.Errorf("array length")
	}

	for i, value := range a {
		if err := checkNetworkContextCollectorContainerIdVariant0(value); err != nil {
			return fmt.Errorf("item %d: %w", i, err)
		}
	}

	return nil
}

func checkNetworkContextServicesItemNamespaceIds(v any) error {
	a, ok := v.([]any)
	if !ok {
		return fmt.Errorf("expected array")
	}

	if len(a) > 8 {
		return fmt.Errorf("array length")
	}

	for i, value := range a {
		if err := checkNetworkContextNetworkName(value); err != nil {
			return fmt.Errorf("item %d: %w", i, err)
		}
	}

	return nil
}

func checkNetworkContextServicesItemAttribution(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"dedicated_namespace", "shared_namespace", "unknown"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkService(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"service_id", "node_id", "role", "selection", "resolution", "container_ids", "namespace_ids", "attribution"}, []string{"service_id", "node_id", "role", "selection", "resolution", "container_ids", "namespace_ids", "attribution"}); err != nil {
		return err
	}

	if value, present := m["service_id"]; present {
		if err := checkNetworkContextNetworkName(value); err != nil {
			return fmt.Errorf("service_id: %w", err)
		}
	}

	if value, present := m["node_id"]; present {
		if err := checkNetworkContextHostId(value); err != nil {
			return fmt.Errorf("node_id: %w", err)
		}
	}

	if value, present := m["role"]; present {
		if err := checkNetworkContextServicesItemRole(value); err != nil {
			return fmt.Errorf("role: %w", err)
		}
	}

	if value, present := m["selection"]; present {
		if err := checkNetworkContextServicesItemSelection(value); err != nil {
			return fmt.Errorf("selection: %w", err)
		}
	}

	if value, present := m["resolution"]; present {
		if err := checkNetworkContextServicesItemResolution(value); err != nil {
			return fmt.Errorf("resolution: %w", err)
		}
	}

	if value, present := m["container_ids"]; present {
		if err := checkNetworkContextServicesItemContainerIds(value); err != nil {
			return fmt.Errorf("container_ids: %w", err)
		}
	}

	if value, present := m["namespace_ids"]; present {
		if err := checkNetworkContextServicesItemNamespaceIds(value); err != nil {
			return fmt.Errorf("namespace_ids: %w", err)
		}
	}

	if value, present := m["attribution"]; present {
		if err := checkNetworkContextServicesItemAttribution(value); err != nil {
			return fmt.Errorf("attribution: %w", err)
		}
	}

	return nil
}

func checkNetworkContextServices(v any) error {
	a, ok := v.([]any)
	if !ok {
		return fmt.Errorf("expected array")
	}

	if len(a) > 16 {
		return fmt.Errorf("array length")
	}

	for i, value := range a {
		if err := checkService(value); err != nil {
			return fmt.Errorf("item %d: %w", i, err)
		}
	}

	return nil
}

func checkNetworkContextNamespacesItemIsHost(v any) error {
	if _, ok := v.(bool); !ok {
		return fmt.Errorf("expected boolean")
	}

	return nil
}

func checkNetworkContextNamespacesItemServiceIds(v any) error {
	a, ok := v.([]any)
	if !ok {
		return fmt.Errorf("expected array")
	}

	if len(a) > 16 {
		return fmt.Errorf("array length")
	}

	for i, value := range a {
		if err := checkNetworkContextNetworkName(value); err != nil {
			return fmt.Errorf("item %d: %w", i, err)
		}
	}

	return nil
}

func checkNamespace(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"id", "inode", "device", "is_host", "service_ids"}, []string{"id", "inode", "device", "is_host", "service_ids"}); err != nil {
		return err
	}

	if value, present := m["id"]; present {
		if err := checkNetworkContextNetworkName(value); err != nil {
			return fmt.Errorf("id: %w", err)
		}
	}

	if value, present := m["inode"]; present {
		if err := checkUint64(value); err != nil {
			return fmt.Errorf("inode: %w", err)
		}
	}

	if value, present := m["device"]; present {
		if err := checkUint64(value); err != nil {
			return fmt.Errorf("device: %w", err)
		}
	}

	if value, present := m["is_host"]; present {
		if err := checkNetworkContextNamespacesItemIsHost(value); err != nil {
			return fmt.Errorf("is_host: %w", err)
		}
	}

	if value, present := m["service_ids"]; present {
		if err := checkNetworkContextNamespacesItemServiceIds(value); err != nil {
			return fmt.Errorf("service_ids: %w", err)
		}
	}

	return nil
}

func checkNetworkContextNamespaces(v any) error {
	a, ok := v.([]any)
	if !ok {
		return fmt.Errorf("expected array")
	}

	if len(a) > 16 {
		return fmt.Errorf("array length")
	}

	for i, value := range a {
		if err := checkNamespace(value); err != nil {
			return fmt.Errorf("item %d: %w", i, err)
		}
	}

	return nil
}

func checkNetworkContextInterfacesItemIfindex(v any) error {
	n, ok := v.(json.Number)
	if !ok {
		return fmt.Errorf("expected OTLP integer")
	}

	u, err := strconv.ParseUint(string(n), 10, 64)
	if err != nil {
		return err
	}

	if u < 1 || u > 4294967295 {
		return fmt.Errorf("integer bounds")
	}

	return nil
}

func checkNetworkContextInterfacesItemScope(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"container", "host_uplink", "ifb", "bridge", "tunnel", "other"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextInterfacesItemMasterId(v any) error {
	return oneOf(v, checkNetworkContextNetworkName, checkNetworkContextCollectorContainerIdVariant1)
}

func checkNetworkContextInterfacesItemDockerNetworkIds(v any) error {
	a, ok := v.([]any)
	if !ok {
		return fmt.Errorf("expected array")
	}

	if len(a) > 16 {
		return fmt.Errorf("array length")
	}

	for i, value := range a {
		if err := checkNetworkContextNetworkName(value); err != nil {
			return fmt.Errorf("item %d: %w", i, err)
		}
	}

	return nil
}

func checkNetworkContextInterfacesItemDiscovery(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"route", "configured", "tc_redirect", "link_relation"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkInterface(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"id", "namespace_id", "ifindex", "name", "kind", "scope", "master_id", "peer_id", "redirect_from_id", "docker_network_ids", "discovery"}, []string{"id", "namespace_id", "ifindex", "name", "kind", "scope", "master_id", "peer_id", "redirect_from_id", "docker_network_ids", "discovery"}); err != nil {
		return err
	}

	if value, present := m["id"]; present {
		if err := checkNetworkContextNetworkName(value); err != nil {
			return fmt.Errorf("id: %w", err)
		}
	}

	if value, present := m["namespace_id"]; present {
		if err := checkNetworkContextNetworkName(value); err != nil {
			return fmt.Errorf("namespace_id: %w", err)
		}
	}

	if value, present := m["ifindex"]; present {
		if err := checkNetworkContextInterfacesItemIfindex(value); err != nil {
			return fmt.Errorf("ifindex: %w", err)
		}
	}

	if value, present := m["name"]; present {
		if err := checkNetworkContextHostProviderVariant0(value); err != nil {
			return fmt.Errorf("name: %w", err)
		}
	}

	if value, present := m["kind"]; present {
		if err := checkNetworkContextCollectorImageArchitectureVariant0(value); err != nil {
			return fmt.Errorf("kind: %w", err)
		}
	}

	if value, present := m["scope"]; present {
		if err := checkNetworkContextInterfacesItemScope(value); err != nil {
			return fmt.Errorf("scope: %w", err)
		}
	}

	if value, present := m["master_id"]; present {
		if err := checkNetworkContextInterfacesItemMasterId(value); err != nil {
			return fmt.Errorf("master_id: %w", err)
		}
	}

	if value, present := m["peer_id"]; present {
		if err := checkNetworkContextInterfacesItemMasterId(value); err != nil {
			return fmt.Errorf("peer_id: %w", err)
		}
	}

	if value, present := m["redirect_from_id"]; present {
		if err := checkNetworkContextInterfacesItemMasterId(value); err != nil {
			return fmt.Errorf("redirect_from_id: %w", err)
		}
	}

	if value, present := m["docker_network_ids"]; present {
		if err := checkNetworkContextInterfacesItemDockerNetworkIds(value); err != nil {
			return fmt.Errorf("docker_network_ids: %w", err)
		}
	}

	if value, present := m["discovery"]; present {
		if err := checkNetworkContextInterfacesItemDiscovery(value); err != nil {
			return fmt.Errorf("discovery: %w", err)
		}
	}

	return nil
}

func checkNetworkContextInterfaces(v any) error {
	a, ok := v.([]any)
	if !ok {
		return fmt.Errorf("expected array")
	}

	if len(a) > 32 {
		return fmt.Errorf("array length")
	}

	for i, value := range a {
		if err := checkInterface(value); err != nil {
			return fmt.Errorf("item %d: %w", i, err)
		}
	}

	return nil
}

func checkNetworkContextSourcesItemKind(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"link", "class", "qdisc"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextSourcesItemTcHandleVariant0(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !pattern("^[0-9a-f]{1,4}:[0-9a-f]{0,4}$").MatchString(s) {
		return fmt.Errorf("string pattern")
	}

	return nil
}

func checkNetworkContextSourcesItemTcHandle(v any) error {
	return oneOf(v, checkNetworkContextSourcesItemTcHandleVariant0, checkNetworkContextPreviousContextIdVariant1)
}

func checkNetworkContextSourcesItemTcParentVariant0(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if utf8.RuneCountInString(s) < 1 || utf8.RuneCountInString(s) > 16 {
		return fmt.Errorf("string length")
	}

	return nil
}

func checkNetworkContextSourcesItemTcParent(v any) error {
	return oneOf(v, checkNetworkContextSourcesItemTcParentVariant0, checkNetworkContextCollectorContainerIdVariant1)
}

func checkNetworkContextSourcesItemTcKind(v any) error {
	return oneOf(v, checkNetworkContextCollectorImageArchitectureVariant0, checkNetworkContextPreviousContextIdVariant1)
}

func checkNetworkContextSourcesItemTrafficScope(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"all", "restricted", "exempt", "unknown"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextSourcesItemServiceDirection(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"upload", "download", "both", "unknown"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextSourcesItemMetricsItemName(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"rx_bytes", "tx_bytes", "rx_packets", "tx_packets", "rx_dropped", "tx_dropped", "rx_errors", "tx_errors", "bytes", "packets", "drops", "overlimits", "requeues", "backlog_bytes", "qlen_packets"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextSourcesItemMetricsItemKind(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"counter", "gauge"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextSourcesItemMetricsItemUnit(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"bytes", "packets", "events"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextSourcesItemMetricsItemWidthBitsInteger(v any) error {
	n, ok := v.(json.Number)
	if !ok {
		return fmt.Errorf("expected OTLP integer")
	}

	u, err := strconv.ParseUint(string(n), 10, 64)
	if err != nil {
		return err
	}

	if u > 9007199254740991 {
		return fmt.Errorf("integer bounds")
	}

	if !slices.Contains([]uint64{32, 64}, u) {
		return fmt.Errorf("integer enum")
	}

	return nil
}

func checkNetworkContextSourcesItemMetricsItemWidthBitsNull(v any) error {
	if v != nil {
		return fmt.Errorf("expected null")
	}

	return nil
}

func checkNetworkContextSourcesItemMetricsItemWidthBits(v any) error {
	return oneOf(v, checkNetworkContextSourcesItemMetricsItemWidthBitsInteger, checkNetworkContextSourcesItemMetricsItemWidthBitsNull)
}

func checkNetworkContextSourcesItemMetricsItemAvailability(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"available", "not_exposed"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkMetric(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"name", "kind", "unit", "width_bits", "availability"}, []string{"name", "kind", "unit", "width_bits", "availability"}); err != nil {
		return err
	}

	if value, present := m["name"]; present {
		if err := checkNetworkContextSourcesItemMetricsItemName(value); err != nil {
			return fmt.Errorf("name: %w", err)
		}
	}

	if value, present := m["kind"]; present {
		if err := checkNetworkContextSourcesItemMetricsItemKind(value); err != nil {
			return fmt.Errorf("kind: %w", err)
		}
	}

	if value, present := m["unit"]; present {
		if err := checkNetworkContextSourcesItemMetricsItemUnit(value); err != nil {
			return fmt.Errorf("unit: %w", err)
		}
	}

	if value, present := m["width_bits"]; present {
		if err := checkNetworkContextSourcesItemMetricsItemWidthBits(value); err != nil {
			return fmt.Errorf("width_bits: %w", err)
		}
	}

	if value, present := m["availability"]; present {
		if err := checkNetworkContextSourcesItemMetricsItemAvailability(value); err != nil {
			return fmt.Errorf("availability: %w", err)
		}
	}

	return nil
}

func checkNetworkContextSourcesItemMetrics(v any) error {
	a, ok := v.([]any)
	if !ok {
		return fmt.Errorf("expected array")
	}

	if len(a) < 1 || len(a) > 8 {
		return fmt.Errorf("array length")
	}

	for i, value := range a {
		if err := checkMetric(value); err != nil {
			return fmt.Errorf("item %d: %w", i, err)
		}
	}

	return nil
}

func checkNetworkContextSourcesItemConfigStatus(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"complete", "partial", "unavailable", "not_applicable"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextSourcesItemConfigParametersItemName(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"rate_bps", "ceil_bps", "quantum_bytes", "burst_bytes", "cburst_bytes", "queue_limit_packets", "queue_limit_bytes", "tx_queue_len_packets", "netem_delay_ns", "netem_jitter_ns", "netem_loss_ppm"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextSourcesItemConfigParametersItemSource(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"kernel_netlink", "tc_json"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkParameter(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"name", "value", "source"}, []string{"name", "value", "source"}); err != nil {
		return err
	}

	if value, present := m["name"]; present {
		if err := checkNetworkContextSourcesItemConfigParametersItemName(value); err != nil {
			return fmt.Errorf("name: %w", err)
		}
	}

	if value, present := m["value"]; present {
		if err := checkUint64(value); err != nil {
			return fmt.Errorf("value: %w", err)
		}
	}

	if value, present := m["source"]; present {
		if err := checkNetworkContextSourcesItemConfigParametersItemSource(value); err != nil {
			return fmt.Errorf("source: %w", err)
		}
	}

	return nil
}

func checkNetworkContextSourcesItemConfigParameters(v any) error {
	a, ok := v.([]any)
	if !ok {
		return fmt.Errorf("expected array")
	}

	if len(a) > 16 {
		return fmt.Errorf("array length")
	}

	for i, value := range a {
		if err := checkParameter(value); err != nil {
			return fmt.Errorf("item %d: %w", i, err)
		}
	}

	return nil
}

func checkNetworkContextSourcesItemConfigDetailGap(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"none", "unsupported_kind", "missing_attributes", "read_failed", "not_applicable"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextSourcesItemConfig(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"status", "observed_at", "parameters", "detail_gap"}, []string{"status", "observed_at", "parameters", "detail_gap"}); err != nil {
		return err
	}

	if value, present := m["status"]; present {
		if err := checkNetworkContextSourcesItemConfigStatus(value); err != nil {
			return fmt.Errorf("status: %w", err)
		}
	}

	if value, present := m["observed_at"]; present {
		if err := checkPoint(value); err != nil {
			return fmt.Errorf("observed_at: %w", err)
		}
	}

	if value, present := m["parameters"]; present {
		if err := checkNetworkContextSourcesItemConfigParameters(value); err != nil {
			return fmt.Errorf("parameters: %w", err)
		}
	}

	if value, present := m["detail_gap"]; present {
		if err := checkNetworkContextSourcesItemConfigDetailGap(value); err != nil {
			return fmt.Errorf("detail_gap: %w", err)
		}
	}

	return nil
}

func checkNetworkContextSourcesItemContinuityReason(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"first_observed", "continued", "object_replaced", "counter_decreased", "monitor_gap", "process_restart", "config_changed", "read_gap_uncertain"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkSource(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"id", "generation", "interface_id", "kind", "tc_handle", "tc_parent", "tc_kind", "traffic_scope", "service_direction", "metrics", "config", "continuity_reason"}, []string{"id", "generation", "interface_id", "kind", "tc_handle", "tc_parent", "tc_kind", "traffic_scope", "service_direction", "metrics", "config", "continuity_reason"}); err != nil {
		return err
	}

	if value, present := m["id"]; present {
		if err := checkNetworkContextNetworkName(value); err != nil {
			return fmt.Errorf("id: %w", err)
		}
	}

	if value, present := m["generation"]; present {
		if err := checkUuid(value); err != nil {
			return fmt.Errorf("generation: %w", err)
		}
	}

	if value, present := m["interface_id"]; present {
		if err := checkNetworkContextNetworkName(value); err != nil {
			return fmt.Errorf("interface_id: %w", err)
		}
	}

	if value, present := m["kind"]; present {
		if err := checkNetworkContextSourcesItemKind(value); err != nil {
			return fmt.Errorf("kind: %w", err)
		}
	}

	if value, present := m["tc_handle"]; present {
		if err := checkNetworkContextSourcesItemTcHandle(value); err != nil {
			return fmt.Errorf("tc_handle: %w", err)
		}
	}

	if value, present := m["tc_parent"]; present {
		if err := checkNetworkContextSourcesItemTcParent(value); err != nil {
			return fmt.Errorf("tc_parent: %w", err)
		}
	}

	if value, present := m["tc_kind"]; present {
		if err := checkNetworkContextSourcesItemTcKind(value); err != nil {
			return fmt.Errorf("tc_kind: %w", err)
		}
	}

	if value, present := m["traffic_scope"]; present {
		if err := checkNetworkContextSourcesItemTrafficScope(value); err != nil {
			return fmt.Errorf("traffic_scope: %w", err)
		}
	}

	if value, present := m["service_direction"]; present {
		if err := checkNetworkContextSourcesItemServiceDirection(value); err != nil {
			return fmt.Errorf("service_direction: %w", err)
		}
	}

	if value, present := m["metrics"]; present {
		if err := checkNetworkContextSourcesItemMetrics(value); err != nil {
			return fmt.Errorf("metrics: %w", err)
		}
	}

	if value, present := m["config"]; present {
		if err := checkNetworkContextSourcesItemConfig(value); err != nil {
			return fmt.Errorf("config: %w", err)
		}
	}

	if value, present := m["continuity_reason"]; present {
		if err := checkNetworkContextSourcesItemContinuityReason(value); err != nil {
			return fmt.Errorf("continuity_reason: %w", err)
		}
	}

	return nil
}

func checkNetworkContextSources(v any) error {
	a, ok := v.([]any)
	if !ok {
		return fmt.Errorf("expected array")
	}

	if len(a) > 64 {
		return fmt.Errorf("array length")
	}

	for i, value := range a {
		if err := checkSource(value); err != nil {
			return fmt.Errorf("item %d: %w", i, err)
		}
	}

	return nil
}

func checkNetworkContextClassifiersItemDirection(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"ingress", "egress"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextClassifiersItemRulesItemProtocol(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"ipv4", "ipv6", "all", "other"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextClassifiersItemRulesItemSelectorVariant0Kind(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if s != "prefix" {
		return fmt.Errorf("unexpected constant")
	}

	return nil
}

func checkNetworkContextClassifiersItemRulesItemSelectorVariant0AddressField(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"source", "destination"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextClassifiersItemRulesItemSelectorVariant0(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"kind", "address_field", "cidr"}, []string{"kind", "address_field", "cidr"}); err != nil {
		return err
	}

	if value, present := m["kind"]; present {
		if err := checkNetworkContextClassifiersItemRulesItemSelectorVariant0Kind(value); err != nil {
			return fmt.Errorf("kind: %w", err)
		}
	}

	if value, present := m["address_field"]; present {
		if err := checkNetworkContextClassifiersItemRulesItemSelectorVariant0AddressField(value); err != nil {
			return fmt.Errorf("address_field: %w", err)
		}
	}

	if value, present := m["cidr"]; present {
		if err := checkNetworkContextHostProviderVariant0(value); err != nil {
			return fmt.Errorf("cidr: %w", err)
		}
	}

	return nil
}

func checkNetworkContextClassifiersItemRulesItemSelectorVariant1Kind(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"all", "unsupported"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkContextClassifiersItemRulesItemSelectorVariant1(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"kind"}, []string{"kind"}); err != nil {
		return err
	}

	if value, present := m["kind"]; present {
		if err := checkNetworkContextClassifiersItemRulesItemSelectorVariant1Kind(value); err != nil {
			return fmt.Errorf("kind: %w", err)
		}
	}

	return nil
}

func checkNetworkContextClassifiersItemRulesItemSelector(v any) error {
	return oneOf(v, checkNetworkContextClassifiersItemRulesItemSelectorVariant0, checkNetworkContextClassifiersItemRulesItemSelectorVariant1)
}

func checkNetworkContextClassifiersItemRulesItemActionVariant0Kind(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if s != "class" {
		return fmt.Errorf("unexpected constant")
	}

	return nil
}

func checkNetworkContextClassifiersItemRulesItemActionVariant0(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"kind", "source_id"}, []string{"kind", "source_id"}); err != nil {
		return err
	}

	if value, present := m["kind"]; present {
		if err := checkNetworkContextClassifiersItemRulesItemActionVariant0Kind(value); err != nil {
			return fmt.Errorf("kind: %w", err)
		}
	}

	if value, present := m["source_id"]; present {
		if err := checkNetworkContextNetworkName(value); err != nil {
			return fmt.Errorf("source_id: %w", err)
		}
	}

	return nil
}

func checkNetworkContextClassifiersItemRulesItemActionVariant1Kind(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if s != "redirect" {
		return fmt.Errorf("unexpected constant")
	}

	return nil
}

func checkNetworkContextClassifiersItemRulesItemActionVariant1(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"kind", "interface_id"}, []string{"kind", "interface_id"}); err != nil {
		return err
	}

	if value, present := m["kind"]; present {
		if err := checkNetworkContextClassifiersItemRulesItemActionVariant1Kind(value); err != nil {
			return fmt.Errorf("kind: %w", err)
		}
	}

	if value, present := m["interface_id"]; present {
		if err := checkNetworkContextNetworkName(value); err != nil {
			return fmt.Errorf("interface_id: %w", err)
		}
	}

	return nil
}

func checkNetworkContextClassifiersItemRulesItemActionVariant2Kind(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if s != "unsupported" {
		return fmt.Errorf("unexpected constant")
	}

	return nil
}

func checkNetworkContextClassifiersItemRulesItemActionVariant2(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"kind"}, []string{"kind"}); err != nil {
		return err
	}

	if value, present := m["kind"]; present {
		if err := checkNetworkContextClassifiersItemRulesItemActionVariant2Kind(value); err != nil {
			return fmt.Errorf("kind: %w", err)
		}
	}

	return nil
}

func checkNetworkContextClassifiersItemRulesItemAction(v any) error {
	return oneOf(v, checkNetworkContextClassifiersItemRulesItemActionVariant0, checkNetworkContextClassifiersItemRulesItemActionVariant1, checkNetworkContextClassifiersItemRulesItemActionVariant2)
}

func checkFilterRule(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"priority", "protocol", "selector", "action"}, []string{"priority", "protocol", "selector", "action"}); err != nil {
		return err
	}

	if value, present := m["priority"]; present {
		if err := checkNetworkContextCoverageExcludedSources(value); err != nil {
			return fmt.Errorf("priority: %w", err)
		}
	}

	if value, present := m["protocol"]; present {
		if err := checkNetworkContextClassifiersItemRulesItemProtocol(value); err != nil {
			return fmt.Errorf("protocol: %w", err)
		}
	}

	if value, present := m["selector"]; present {
		if err := checkNetworkContextClassifiersItemRulesItemSelector(value); err != nil {
			return fmt.Errorf("selector: %w", err)
		}
	}

	if value, present := m["action"]; present {
		if err := checkNetworkContextClassifiersItemRulesItemAction(value); err != nil {
			return fmt.Errorf("action: %w", err)
		}
	}

	return nil
}

func checkNetworkContextClassifiersItemRules(v any) error {
	a, ok := v.([]any)
	if !ok {
		return fmt.Errorf("expected array")
	}

	if len(a) > 128 {
		return fmt.Errorf("array length")
	}

	for i, value := range a {
		if err := checkFilterRule(value); err != nil {
			return fmt.Errorf("item %d: %w", i, err)
		}
	}

	return nil
}

func checkClassifier(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"interface_id", "direction", "observed_at", "status", "default_class_source_id", "rules"}, []string{"interface_id", "direction", "observed_at", "status", "default_class_source_id", "rules"}); err != nil {
		return err
	}

	if value, present := m["interface_id"]; present {
		if err := checkNetworkContextNetworkName(value); err != nil {
			return fmt.Errorf("interface_id: %w", err)
		}
	}

	if value, present := m["direction"]; present {
		if err := checkNetworkContextClassifiersItemDirection(value); err != nil {
			return fmt.Errorf("direction: %w", err)
		}
	}

	if value, present := m["observed_at"]; present {
		if err := checkPoint(value); err != nil {
			return fmt.Errorf("observed_at: %w", err)
		}
	}

	if value, present := m["status"]; present {
		if err := checkNetworkContextCoverageNamespaceDiscovery(value); err != nil {
			return fmt.Errorf("status: %w", err)
		}
	}

	if value, present := m["default_class_source_id"]; present {
		if err := checkNetworkContextInterfacesItemMasterId(value); err != nil {
			return fmt.Errorf("default_class_source_id: %w", err)
		}
	}

	if value, present := m["rules"]; present {
		if err := checkNetworkContextClassifiersItemRules(value); err != nil {
			return fmt.Errorf("rules: %w", err)
		}
	}

	return nil
}

func checkNetworkContextClassifiers(v any) error {
	a, ok := v.([]any)
	if !ok {
		return fmt.Errorf("expected array")
	}

	if len(a) > 32 {
		return fmt.Errorf("array length")
	}

	for i, value := range a {
		if err := checkClassifier(value); err != nil {
			return fmt.Errorf("item %d: %w", i, err)
		}
	}

	return nil
}

//nolint:gocyclo // Validate every required field of the fixed context schema in one pass.
func checkNetworkContext(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"contract_version", "network", "host", "deployment_ref", "instrumentation_revision", "mode", "collector_container_id", "collector_image", "observed_at", "previous_context_id", "clock", "schedule", "coverage", "containers", "services", "namespaces", "interfaces", "sources", "classifiers"}, []string{"contract_version", "network", "host", "deployment_ref", "instrumentation_revision", "mode", "collector_container_id", "collector_image", "observed_at", "previous_context_id", "clock", "schedule", "coverage", "containers", "services", "namespaces", "interfaces", "sources", "classifiers"}); err != nil {
		return err
	}

	if value, present := m["contract_version"]; present {
		if err := checkNetworkContextContractVersion(value); err != nil {
			return fmt.Errorf("contract_version: %w", err)
		}
	}

	if value, present := m["network"]; present {
		if err := checkNetworkContextNetwork(value); err != nil {
			return fmt.Errorf("network: %w", err)
		}
	}

	if value, present := m["host"]; present {
		if err := checkNetworkContextHost(value); err != nil {
			return fmt.Errorf("host: %w", err)
		}
	}

	if value, present := m["deployment_ref"]; present {
		if err := checkNetworkContextDeploymentRef(value); err != nil {
			return fmt.Errorf("deployment_ref: %w", err)
		}
	}

	if value, present := m["instrumentation_revision"]; present {
		if err := checkNetworkContextNetworkName(value); err != nil {
			return fmt.Errorf("instrumentation_revision: %w", err)
		}
	}

	if value, present := m["mode"]; present {
		if err := checkNetworkContextMode(value); err != nil {
			return fmt.Errorf("mode: %w", err)
		}
	}

	if value, present := m["collector_container_id"]; present {
		if err := checkNetworkContextCollectorContainerId(value); err != nil {
			return fmt.Errorf("collector_container_id: %w", err)
		}
	}

	if value, present := m["collector_image"]; present {
		if err := checkImage(value); err != nil {
			return fmt.Errorf("collector_image: %w", err)
		}
	}

	if value, present := m["observed_at"]; present {
		if err := checkPoint(value); err != nil {
			return fmt.Errorf("observed_at: %w", err)
		}
	}

	if value, present := m["previous_context_id"]; present {
		if err := checkNetworkContextPreviousContextId(value); err != nil {
			return fmt.Errorf("previous_context_id: %w", err)
		}
	}

	if value, present := m["clock"]; present {
		if err := checkNetworkContextClock(value); err != nil {
			return fmt.Errorf("clock: %w", err)
		}
	}

	if value, present := m["schedule"]; present {
		if err := checkNetworkContextSchedule(value); err != nil {
			return fmt.Errorf("schedule: %w", err)
		}
	}

	if value, present := m["coverage"]; present {
		if err := checkNetworkContextCoverage(value); err != nil {
			return fmt.Errorf("coverage: %w", err)
		}
	}

	if value, present := m["containers"]; present {
		if err := checkNetworkContextContainers(value); err != nil {
			return fmt.Errorf("containers: %w", err)
		}
	}

	if value, present := m["services"]; present {
		if err := checkNetworkContextServices(value); err != nil {
			return fmt.Errorf("services: %w", err)
		}
	}

	if value, present := m["namespaces"]; present {
		if err := checkNetworkContextNamespaces(value); err != nil {
			return fmt.Errorf("namespaces: %w", err)
		}
	}

	if value, present := m["interfaces"]; present {
		if err := checkNetworkContextInterfaces(value); err != nil {
			return fmt.Errorf("interfaces: %w", err)
		}
	}

	if value, present := m["sources"]; present {
		if err := checkNetworkContextSources(value); err != nil {
			return fmt.Errorf("sources: %w", err)
		}
	}

	if value, present := m["classifiers"]; present {
		if err := checkNetworkContextClassifiers(value); err != nil {
			return fmt.Errorf("classifiers: %w", err)
		}
	}

	return nil
}

func checkNetworkSamplesWindowSeq(v any) error {
	n, ok := v.(json.Number)
	if !ok {
		return fmt.Errorf("expected OTLP integer")
	}

	u, err := strconv.ParseUint(string(n), 10, 64)
	if err != nil {
		return err
	}

	if u > 9007199254740991 {
		return fmt.Errorf("integer bounds")
	}

	return nil
}

func checkNetworkSamplesClockContinuity(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"within_tolerance", "discontinuity", "unknown"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkSamplesFragmentIndex(v any) error {
	n, ok := v.(json.Number)
	if !ok {
		return fmt.Errorf("expected OTLP integer")
	}

	u, err := strconv.ParseUint(string(n), 10, 64)
	if err != nil {
		return err
	}

	if u > 15 {
		return fmt.Errorf("integer bounds")
	}

	return nil
}

func checkNetworkSamplesFragmentCount(v any) error {
	n, ok := v.(json.Number)
	if !ok {
		return fmt.Errorf("expected OTLP integer")
	}

	u, err := strconv.ParseUint(string(n), 10, 64)
	if err != nil {
		return err
	}

	if u < 1 || u > 16 {
		return fmt.Errorf("integer bounds")
	}

	return nil
}

func checkNetworkSamplesSourceResultsItemStatus(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"observed", "partially_observed", "not_observed", "not_applicable"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkSamplesSourceResultsItemExpectedPolls(v any) error {
	n, ok := v.(json.Number)
	if !ok {
		return fmt.Errorf("expected OTLP integer")
	}

	u, err := strconv.ParseUint(string(n), 10, 64)
	if err != nil {
		return err
	}

	if u > 10 {
		return fmt.Errorf("integer bounds")
	}

	return nil
}

func checkNetworkSamplesSourceResultsItemReason(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"none", "startup", "retired", "context_changed", "sampler_late", "source_unavailable", "read_failed", "multiple"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkSamplesSourceResultsItem(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"source_id", "status", "expected_polls", "attempted_polls", "missed_polls", "reason"}, []string{"source_id", "status", "expected_polls", "attempted_polls", "missed_polls", "reason"}); err != nil {
		return err
	}

	if value, present := m["source_id"]; present {
		if err := checkNetworkContextNetworkName(value); err != nil {
			return fmt.Errorf("source_id: %w", err)
		}
	}

	if value, present := m["status"]; present {
		if err := checkNetworkSamplesSourceResultsItemStatus(value); err != nil {
			return fmt.Errorf("status: %w", err)
		}
	}

	if value, present := m["expected_polls"]; present {
		if err := checkNetworkSamplesSourceResultsItemExpectedPolls(value); err != nil {
			return fmt.Errorf("expected_polls: %w", err)
		}
	}

	if value, present := m["attempted_polls"]; present {
		if err := checkNetworkSamplesSourceResultsItemExpectedPolls(value); err != nil {
			return fmt.Errorf("attempted_polls: %w", err)
		}
	}

	if value, present := m["missed_polls"]; present {
		if err := checkNetworkSamplesSourceResultsItemExpectedPolls(value); err != nil {
			return fmt.Errorf("missed_polls: %w", err)
		}
	}

	if value, present := m["reason"]; present {
		if err := checkNetworkSamplesSourceResultsItemReason(value); err != nil {
			return fmt.Errorf("reason: %w", err)
		}
	}

	return nil
}

func checkNetworkSamplesSourceResults(v any) error {
	a, ok := v.([]any)
	if !ok {
		return fmt.Errorf("expected array")
	}

	if len(a) < 1 || len(a) > 64 {
		return fmt.Errorf("array length")
	}

	for i, value := range a {
		if err := checkNetworkSamplesSourceResultsItem(value); err != nil {
			return fmt.Errorf("item %d: %w", i, err)
		}
	}

	return nil
}

func checkNetworkSamplesObservationsItemStatus(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"ok", "partial_dump", "read_error", "timeout", "source_unavailable"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkSamplesObservationsItemValuesItemVariant1Missing(v any) error {
	s, ok := v.(string)
	if !ok {
		return fmt.Errorf("expected string")
	}

	if !slices.Contains([]string{"not_exposed", "not_observed", "read_error", "partial_dump", "source_unavailable"}, s) {
		return fmt.Errorf("string enum")
	}

	return nil
}

func checkNetworkSamplesObservationsItemValuesItemVariant1(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"missing"}, []string{"missing"}); err != nil {
		return err
	}

	if value, present := m["missing"]; present {
		if err := checkNetworkSamplesObservationsItemValuesItemVariant1Missing(value); err != nil {
			return fmt.Errorf("missing: %w", err)
		}
	}

	return nil
}

func checkValue(v any) error {
	return oneOf(v, checkUint64, checkNetworkSamplesObservationsItemValuesItemVariant1)
}

func checkNetworkSamplesObservationsItemValues(v any) error {
	a, ok := v.([]any)
	if !ok {
		return fmt.Errorf("expected array")
	}

	if len(a) < 1 || len(a) > 8 {
		return fmt.Errorf("array length")
	}

	for i, value := range a {
		if err := checkValue(value); err != nil {
			return fmt.Errorf("item %d: %w", i, err)
		}
	}

	return nil
}

func checkObservation(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"source_id", "poll_seq", "read_start_mono_ns", "read_end_mono_ns", "status", "values"}, []string{"source_id", "poll_seq", "read_start_mono_ns", "read_end_mono_ns", "status", "values"}); err != nil {
		return err
	}

	if value, present := m["source_id"]; present {
		if err := checkNetworkContextNetworkName(value); err != nil {
			return fmt.Errorf("source_id: %w", err)
		}
	}

	if value, present := m["poll_seq"]; present {
		if err := checkNetworkSamplesWindowSeq(value); err != nil {
			return fmt.Errorf("poll_seq: %w", err)
		}
	}

	if value, present := m["read_start_mono_ns"]; present {
		if err := checkNs(value); err != nil {
			return fmt.Errorf("read_start_mono_ns: %w", err)
		}
	}

	if value, present := m["read_end_mono_ns"]; present {
		if err := checkNs(value); err != nil {
			return fmt.Errorf("read_end_mono_ns: %w", err)
		}
	}

	if value, present := m["status"]; present {
		if err := checkNetworkSamplesObservationsItemStatus(value); err != nil {
			return fmt.Errorf("status: %w", err)
		}
	}

	if value, present := m["values"]; present {
		if err := checkNetworkSamplesObservationsItemValues(value); err != nil {
			return fmt.Errorf("values: %w", err)
		}
	}

	return nil
}

func checkNetworkSamplesObservations(v any) error {
	a, ok := v.([]any)
	if !ok {
		return fmt.Errorf("expected array")
	}

	if len(a) > 640 {
		return fmt.Errorf("array length")
	}

	for i, value := range a {
		if err := checkObservation(value); err != nil {
			return fmt.Errorf("item %d: %w", i, err)
		}
	}

	return nil
}

func checkNetworkSamples(v any) error {
	m, ok := v.(map[string]any)
	if !ok {
		return fmt.Errorf("expected object")
	}

	if err := keys(m, []string{"contract_version", "window_seq", "window_start_mono_ns", "window_end_mono_ns", "start_anchor", "anchor", "clock_continuity", "fragment_index", "fragment_count", "source_results", "observations"}, []string{"contract_version", "window_seq", "window_start_mono_ns", "window_end_mono_ns", "start_anchor", "anchor", "clock_continuity", "fragment_index", "fragment_count", "source_results", "observations"}); err != nil {
		return err
	}

	if value, present := m["contract_version"]; present {
		if err := checkNetworkContextContractVersion(value); err != nil {
			return fmt.Errorf("contract_version: %w", err)
		}
	}

	if value, present := m["window_seq"]; present {
		if err := checkNetworkSamplesWindowSeq(value); err != nil {
			return fmt.Errorf("window_seq: %w", err)
		}
	}

	if value, present := m["window_start_mono_ns"]; present {
		if err := checkNs(value); err != nil {
			return fmt.Errorf("window_start_mono_ns: %w", err)
		}
	}

	if value, present := m["window_end_mono_ns"]; present {
		if err := checkNs(value); err != nil {
			return fmt.Errorf("window_end_mono_ns: %w", err)
		}
	}

	if value, present := m["start_anchor"]; present {
		if err := checkPoint(value); err != nil {
			return fmt.Errorf("start_anchor: %w", err)
		}
	}

	if value, present := m["anchor"]; present {
		if err := checkPoint(value); err != nil {
			return fmt.Errorf("anchor: %w", err)
		}
	}

	if value, present := m["clock_continuity"]; present {
		if err := checkNetworkSamplesClockContinuity(value); err != nil {
			return fmt.Errorf("clock_continuity: %w", err)
		}
	}

	if value, present := m["fragment_index"]; present {
		if err := checkNetworkSamplesFragmentIndex(value); err != nil {
			return fmt.Errorf("fragment_index: %w", err)
		}
	}

	if value, present := m["fragment_count"]; present {
		if err := checkNetworkSamplesFragmentCount(value); err != nil {
			return fmt.Errorf("fragment_count: %w", err)
		}
	}

	if value, present := m["source_results"]; present {
		if err := checkNetworkSamplesSourceResults(value); err != nil {
			return fmt.Errorf("source_results: %w", err)
		}
	}

	if value, present := m["observations"]; present {
		if err := checkNetworkSamplesObservations(value); err != nil {
			return fmt.Errorf("observations: %w", err)
		}
	}

	return nil
}
