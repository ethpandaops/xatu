package infra

import (
	"github.com/ethpandaops/xatu/pkg/proto/telemetry"
	pb "github.com/ethpandaops/xatu/pkg/proto/telemetry/infra"
)

//nolint:gocyclo // Flat typed mapping preserves the external context field order and explicit array counts.
func decodeNetworkContext(d map[string]any, envelope *telemetry.Envelope) *pb.NetworkContext {
	p := &pb.NetworkContext{Envelope: envelope}
	v3 := first(d, []string{"contract_version"})
	p.ContractVersion = stringValue(v3)
	v4 := first(d, []string{"network", "name"})
	p.NetworkName = stringValue(v4)
	v6 := first(d, []string{"network", "genesis_validators_root"})
	p.NetworkGenesisValidatorsRoot = stringValue(v6)
	p.NetworkGenesisValidatorsRootMissing = missing(v6)
	v7 := first(d, []string{"host", "id"})
	p.HostId = stringValue(v7)
	v8 := first(d, []string{"host", "boot_id"})
	p.HostBootId = stringValue(v8)
	v10 := first(d, []string{"host", "provider"})
	p.HostProvider = stringValue(v10)
	p.HostProviderMissing = missing(v10)
	v12 := first(d, []string{"host", "region"})
	p.HostRegion = stringValue(v12)
	p.HostRegionMissing = missing(v12)
	v14 := first(d, []string{"host", "instance_id"})
	p.HostInstanceId = stringValue(v14)
	p.HostInstanceIdMissing = missing(v14)
	v16 := first(d, []string{"host", "instance_type"})
	p.HostInstanceType = stringValue(v16)
	p.HostInstanceTypeMissing = missing(v16)
	v17 := first(d, []string{"host", "cap_status"})
	p.HostCapStatus = stringValue(v17)
	v18 := first(d, []string{"host", "provider_caps", "$count"})

	p.HostProviderCapsCount = uintValue(v18)
	for _, v := range leaves(d, []string{"host", "provider_caps", "*", "direction"}) {
		p.HostProviderCapsDirection = append(p.HostProviderCapsDirection, stringValue(v))
	}

	for _, v := range leaves(d, []string{"host", "provider_caps", "*", "bps"}) {
		p.HostProviderCapsBps = append(p.HostProviderCapsBps, uintValue(v))
	}

	for _, v := range leaves(d, []string{"host", "provider_caps", "*", "meaning"}) {
		p.HostProviderCapsMeaning = append(p.HostProviderCapsMeaning, stringValue(v))
	}

	for _, v := range leaves(d, []string{"host", "provider_caps", "*", "scope"}) {
		p.HostProviderCapsScope = append(p.HostProviderCapsScope, stringValue(v))
	}

	for _, v := range leaves(d, []string{"host", "provider_caps", "*", "source_ref"}) {
		p.HostProviderCapsSourceRef = append(p.HostProviderCapsSourceRef, stringValue(v))
	}

	for _, v := range leaves(d, []string{"host", "provider_caps", "*", "verified_unix_ns"}) {
		p.HostProviderCapsVerifiedUnixNs = append(p.HostProviderCapsVerifiedUnixNs, uintValue(v))
	}

	for _, v := range leaves(d, []string{"host", "provider_caps", "*", "valid_from_unix_ns"}) {
		p.HostProviderCapsValidFromUnixNs = append(p.HostProviderCapsValidFromUnixNs, uintValue(v))
		p.HostProviderCapsValidFromUnixNsMissing = append(p.HostProviderCapsValidFromUnixNsMissing, missing(v))
	}

	for _, v := range leaves(d, []string{"host", "provider_caps", "*", "valid_until_unix_ns"}) {
		p.HostProviderCapsValidUntilUnixNs = append(p.HostProviderCapsValidUntilUnixNs, uintValue(v))
		p.HostProviderCapsValidUntilUnixNsMissing = append(p.HostProviderCapsValidUntilUnixNsMissing, missing(v))
	}

	v30 := first(d, []string{"deployment_ref"})
	p.DeploymentRef = stringValue(v30)
	p.DeploymentRefMissing = missing(v30)
	v31 := first(d, []string{"instrumentation_revision"})
	p.InstrumentationRevision = stringValue(v31)
	v32 := first(d, []string{"mode"})
	p.CollectionMode = stringValue(v32)
	v34 := first(d, []string{"collector_container_id"})
	p.CollectorContainerId = stringValue(v34)
	p.CollectorContainerIdMissing = missing(v34)
	v36 := first(d, []string{"collector_image", "requested_ref"})
	p.CollectorImageRequestedRef = stringValue(v36)
	p.CollectorImageRequestedRefMissing = missing(v36)
	v38 := first(d, []string{"collector_image", "image_config_digest"})
	p.CollectorImageImageConfigDigest = stringValue(v38)
	p.CollectorImageImageConfigDigestMissing = missing(v38)
	v39 := first(d, []string{"collector_image", "repo_digests", "$count"})

	p.CollectorImageRepoDigestsCount = uintValue(v39)
	for _, v := range leaves(d, []string{"collector_image", "repo_digests", "*", "reference"}) {
		p.CollectorImageRepoDigestsReference = append(p.CollectorImageRepoDigestsReference, stringValue(v))
	}

	for _, v := range leaves(d, []string{"collector_image", "repo_digests", "*", "digest"}) {
		p.CollectorImageRepoDigestsDigest = append(p.CollectorImageRepoDigestsDigest, stringValue(v))
	}

	for _, v := range leaves(d, []string{"collector_image", "repo_digests", "*", "kind"}) {
		p.CollectorImageRepoDigestsKind = append(p.CollectorImageRepoDigestsKind, stringValue(v))
	}

	v43 := first(d, []string{"collector_image", "repo_digests_status"})
	p.CollectorImageRepoDigestsStatus = stringValue(v43)
	v45 := first(d, []string{"collector_image", "architecture"})
	p.CollectorImageArchitecture = stringValue(v45)
	p.CollectorImageArchitectureMissing = missing(v45)
	v47 := first(d, []string{"collector_image", "source_revision"})
	p.CollectorImageSourceRevision = stringValue(v47)
	p.CollectorImageSourceRevisionMissing = missing(v47)
	v48 := first(d, []string{"observed_at", "unix_ns"})
	p.ObservedAtUnixNs = uintValue(v48)
	v49 := first(d, []string{"observed_at", "mono_ns"})
	p.ObservedAtMonoNs = uintValue(v49)
	v50 := first(d, []string{"observed_at", "pair_span_ns"})
	p.ObservedAtPairSpanNs = uintValue(v50)
	v52 := first(d, []string{"previous_context_id"})
	p.PreviousContextId = stringValue(v52)
	p.PreviousContextIdMissing = missing(v52)
	v53 := first(d, []string{"clock", "source_process_id"})
	p.ClockSourceProcessId = stringValue(v53)
	v54 := first(d, []string{"clock", "monotonic_origin"})
	p.ClockMonotonicOrigin = stringValue(v54)
	v55 := first(d, []string{"clock", "monotonic_resolution_ns"})
	p.ClockMonotonicResolutionNs = uintValue(v55)
	v56 := first(d, []string{"clock", "wall_resolution_ns"})
	p.ClockWallResolutionNs = uintValue(v56)
	v57 := first(d, []string{"clock", "step_tolerance_ns"})
	p.ClockStepToleranceNs = stringValue(v57)
	v58 := first(d, []string{"schedule", "interval_ns"})
	p.ScheduleIntervalNs = stringValue(v58)
	v59 := first(d, []string{"schedule", "batch_interval_ns"})
	p.ScheduleBatchIntervalNs = stringValue(v59)
	v60 := first(d, []string{"schedule", "reconcile_interval_ns"})
	p.ScheduleReconcileIntervalNs = uintValue(v60)
	v61 := first(d, []string{"coverage", "namespace_discovery"})
	p.CoverageNamespaceDiscovery = stringValue(v61)
	v62 := first(d, []string{"coverage", "host_uplink_discovery"})
	p.CoverageHostUplinkDiscovery = stringValue(v62)
	v63 := first(d, []string{"coverage", "tc_configuration"})
	p.CoverageTcConfiguration = stringValue(v63)
	v64 := first(d, []string{"coverage", "change_monitor"})
	p.CoverageChangeMonitor = stringValue(v64)
	v65 := first(d, []string{"coverage", "excluded_sources"})
	p.CoverageExcludedSources = uintValue(v65)
	v66 := first(d, []string{"coverage", "exclusion_reason"})
	p.CoverageExclusionReason = stringValue(v66)
	v67 := first(d, []string{"containers", "$count"})

	p.ContainersCount = uintValue(v67)
	for _, v := range leaves(d, []string{"containers", "*", "id"}) {
		p.ContainersId = append(p.ContainersId, stringValue(v))
	}

	for _, v := range leaves(d, []string{"containers", "*", "name"}) {
		p.ContainersName = append(p.ContainersName, stringValue(v))
	}

	for _, v := range leaves(d, []string{"containers", "*", "started_unix_ns"}) {
		p.ContainersStartedUnixNs = append(p.ContainersStartedUnixNs, uintValue(v))
	}

	for _, v := range leaves(d, []string{"containers", "*", "network_mode"}) {
		p.ContainersNetworkMode = append(p.ContainersNetworkMode, stringValue(v))
	}

	for _, v := range leaves(d, []string{"containers", "*", "namespace_id"}) {
		p.ContainersNamespaceId = append(p.ContainersNamespaceId, stringValue(v))
		p.ContainersNamespaceIdMissing = append(p.ContainersNamespaceIdMissing, missing(v))
	}

	for _, v := range leaves(d, []string{"containers", "*", "image", "requested_ref"}) {
		p.ContainersImageRequestedRef = append(p.ContainersImageRequestedRef, stringValue(v))
		p.ContainersImageRequestedRefMissing = append(p.ContainersImageRequestedRefMissing, missing(v))
	}

	for _, v := range leaves(d, []string{"containers", "*", "image", "image_config_digest"}) {
		p.ContainersImageImageConfigDigest = append(p.ContainersImageImageConfigDigest, stringValue(v))
		p.ContainersImageImageConfigDigestMissing = append(p.ContainersImageImageConfigDigestMissing, missing(v))
	}

	for _, v := range leaves(d, []string{"containers", "*", "image", "repo_digests", "$count"}) {
		p.ContainersImageRepoDigestsCount = append(p.ContainersImageRepoDigestsCount, uintValue(v))
	}

	for _, v := range leaves(d, []string{"containers", "*", "image", "repo_digests", "*", "reference"}) {
		p.ContainersImageRepoDigestsReference = append(p.ContainersImageRepoDigestsReference, stringValue(v))
	}

	for _, v := range leaves(d, []string{"containers", "*", "image", "repo_digests", "*", "digest"}) {
		p.ContainersImageRepoDigestsDigest = append(p.ContainersImageRepoDigestsDigest, stringValue(v))
	}

	for _, v := range leaves(d, []string{"containers", "*", "image", "repo_digests", "*", "kind"}) {
		p.ContainersImageRepoDigestsKind = append(p.ContainersImageRepoDigestsKind, stringValue(v))
	}

	for _, v := range leaves(d, []string{"containers", "*", "image", "repo_digests_status"}) {
		p.ContainersImageRepoDigestsStatus = append(p.ContainersImageRepoDigestsStatus, stringValue(v))
	}

	for _, v := range leaves(d, []string{"containers", "*", "image", "architecture"}) {
		p.ContainersImageArchitecture = append(p.ContainersImageArchitecture, stringValue(v))
		p.ContainersImageArchitectureMissing = append(p.ContainersImageArchitectureMissing, missing(v))
	}

	for _, v := range leaves(d, []string{"containers", "*", "image", "source_revision"}) {
		p.ContainersImageSourceRevision = append(p.ContainersImageSourceRevision, stringValue(v))
		p.ContainersImageSourceRevisionMissing = append(p.ContainersImageSourceRevisionMissing, missing(v))
	}

	v87 := first(d, []string{"services", "$count"})

	p.ServicesCount = uintValue(v87)
	for _, v := range leaves(d, []string{"services", "*", "service_id"}) {
		p.ServicesServiceId = append(p.ServicesServiceId, stringValue(v))
	}

	for _, v := range leaves(d, []string{"services", "*", "node_id"}) {
		p.ServicesNodeId = append(p.ServicesNodeId, stringValue(v))
	}

	for _, v := range leaves(d, []string{"services", "*", "role"}) {
		p.ServicesRole = append(p.ServicesRole, stringValue(v))
	}

	for _, v := range leaves(d, []string{"services", "*", "selection", "kind"}) {
		p.ServicesSelectionKind = append(p.ServicesSelectionKind, stringValue(v))
	}

	for _, v := range leaves(d, []string{"services", "*", "selection", "reference"}) {
		p.ServicesSelectionReference = append(p.ServicesSelectionReference, stringValue(v))
	}

	for _, v := range leaves(d, []string{"services", "*", "resolution"}) {
		p.ServicesResolution = append(p.ServicesResolution, stringValue(v))
	}

	for _, v := range leaves(d, []string{"services", "*", "container_ids", "$count"}) {
		p.ServicesContainerIdsCount = append(p.ServicesContainerIdsCount, uintValue(v))
	}

	for _, v := range leaves(d, []string{"services", "*", "container_ids", "*"}) {
		p.ServicesContainerIds = append(p.ServicesContainerIds, stringValue(v))
	}

	for _, v := range leaves(d, []string{"services", "*", "namespace_ids", "$count"}) {
		p.ServicesNamespaceIdsCount = append(p.ServicesNamespaceIdsCount, uintValue(v))
	}

	for _, v := range leaves(d, []string{"services", "*", "namespace_ids", "*"}) {
		p.ServicesNamespaceIds = append(p.ServicesNamespaceIds, stringValue(v))
	}

	for _, v := range leaves(d, []string{"services", "*", "attribution"}) {
		p.ServicesAttribution = append(p.ServicesAttribution, stringValue(v))
	}

	v99 := first(d, []string{"namespaces", "$count"})

	p.NamespacesCount = uintValue(v99)
	for _, v := range leaves(d, []string{"namespaces", "*", "id"}) {
		p.NamespacesId = append(p.NamespacesId, stringValue(v))
	}

	for _, v := range leaves(d, []string{"namespaces", "*", "inode"}) {
		p.NamespacesInode = append(p.NamespacesInode, uintValue(v))
	}

	for _, v := range leaves(d, []string{"namespaces", "*", "device"}) {
		p.NamespacesDevice = append(p.NamespacesDevice, uintValue(v))
	}

	for _, v := range leaves(d, []string{"namespaces", "*", "is_host"}) {
		p.NamespacesIsHost = append(p.NamespacesIsHost, boolValue(v))
	}

	for _, v := range leaves(d, []string{"namespaces", "*", "service_ids", "$count"}) {
		p.NamespacesServiceIdsCount = append(p.NamespacesServiceIdsCount, uintValue(v))
	}

	for _, v := range leaves(d, []string{"namespaces", "*", "service_ids", "*"}) {
		p.NamespacesServiceIds = append(p.NamespacesServiceIds, stringValue(v))
	}

	v106 := first(d, []string{"interfaces", "$count"})

	p.InterfacesCount = uintValue(v106)
	for _, v := range leaves(d, []string{"interfaces", "*", "id"}) {
		p.InterfacesId = append(p.InterfacesId, stringValue(v))
	}

	for _, v := range leaves(d, []string{"interfaces", "*", "namespace_id"}) {
		p.InterfacesNamespaceId = append(p.InterfacesNamespaceId, stringValue(v))
	}

	for _, v := range leaves(d, []string{"interfaces", "*", "ifindex"}) {
		p.InterfacesIfindex = append(p.InterfacesIfindex, uintValue(v))
	}

	for _, v := range leaves(d, []string{"interfaces", "*", "name"}) {
		p.InterfacesName = append(p.InterfacesName, stringValue(v))
	}

	for _, v := range leaves(d, []string{"interfaces", "*", "kind"}) {
		p.InterfacesKind = append(p.InterfacesKind, stringValue(v))
	}

	for _, v := range leaves(d, []string{"interfaces", "*", "scope"}) {
		p.InterfacesScope = append(p.InterfacesScope, stringValue(v))
	}

	for _, v := range leaves(d, []string{"interfaces", "*", "master_id"}) {
		p.InterfacesMasterId = append(p.InterfacesMasterId, stringValue(v))
		p.InterfacesMasterIdMissing = append(p.InterfacesMasterIdMissing, missing(v))
	}

	for _, v := range leaves(d, []string{"interfaces", "*", "peer_id"}) {
		p.InterfacesPeerId = append(p.InterfacesPeerId, stringValue(v))
		p.InterfacesPeerIdMissing = append(p.InterfacesPeerIdMissing, missing(v))
	}

	for _, v := range leaves(d, []string{"interfaces", "*", "redirect_from_id"}) {
		p.InterfacesRedirectFromId = append(p.InterfacesRedirectFromId, stringValue(v))
		p.InterfacesRedirectFromIdMissing = append(p.InterfacesRedirectFromIdMissing, missing(v))
	}

	for _, v := range leaves(d, []string{"interfaces", "*", "docker_network_ids", "$count"}) {
		p.InterfacesDockerNetworkIdsCount = append(p.InterfacesDockerNetworkIdsCount, uintValue(v))
	}

	for _, v := range leaves(d, []string{"interfaces", "*", "docker_network_ids", "*"}) {
		p.InterfacesDockerNetworkIds = append(p.InterfacesDockerNetworkIds, stringValue(v))
	}

	for _, v := range leaves(d, []string{"interfaces", "*", "discovery"}) {
		p.InterfacesDiscovery = append(p.InterfacesDiscovery, stringValue(v))
	}

	v122 := first(d, []string{"sources", "$count"})

	p.SourcesCount = uintValue(v122)
	for _, v := range leaves(d, []string{"sources", "*", "id"}) {
		p.SourcesId = append(p.SourcesId, stringValue(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "generation"}) {
		p.SourcesGeneration = append(p.SourcesGeneration, stringValue(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "interface_id"}) {
		p.SourcesInterfaceId = append(p.SourcesInterfaceId, stringValue(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "kind"}) {
		p.SourcesKind = append(p.SourcesKind, stringValue(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "tc_handle"}) {
		p.SourcesTcHandle = append(p.SourcesTcHandle, stringValue(v))
		p.SourcesTcHandleMissing = append(p.SourcesTcHandleMissing, missing(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "tc_parent"}) {
		p.SourcesTcParent = append(p.SourcesTcParent, stringValue(v))
		p.SourcesTcParentMissing = append(p.SourcesTcParentMissing, missing(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "tc_kind"}) {
		p.SourcesTcKind = append(p.SourcesTcKind, stringValue(v))
		p.SourcesTcKindMissing = append(p.SourcesTcKindMissing, missing(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "traffic_scope"}) {
		p.SourcesTrafficScope = append(p.SourcesTrafficScope, stringValue(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "service_direction"}) {
		p.SourcesServiceDirection = append(p.SourcesServiceDirection, stringValue(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "metrics", "$count"}) {
		p.SourcesMetricsCount = append(p.SourcesMetricsCount, uintValue(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "metrics", "*", "name"}) {
		p.SourcesMetricsName = append(p.SourcesMetricsName, stringValue(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "metrics", "*", "kind"}) {
		p.SourcesMetricsKind = append(p.SourcesMetricsKind, stringValue(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "metrics", "*", "unit"}) {
		p.SourcesMetricsUnit = append(p.SourcesMetricsUnit, stringValue(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "metrics", "*", "width_bits"}) {
		p.SourcesMetricsWidthBits = append(p.SourcesMetricsWidthBits, uintValue(v))
		p.SourcesMetricsWidthBitsMissing = append(p.SourcesMetricsWidthBitsMissing, missing(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "metrics", "*", "availability"}) {
		p.SourcesMetricsAvailability = append(p.SourcesMetricsAvailability, stringValue(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "config", "status"}) {
		p.SourcesConfigStatus = append(p.SourcesConfigStatus, stringValue(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "config", "observed_at", "unix_ns"}) {
		p.SourcesConfigObservedAtUnixNs = append(p.SourcesConfigObservedAtUnixNs, uintValue(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "config", "observed_at", "mono_ns"}) {
		p.SourcesConfigObservedAtMonoNs = append(p.SourcesConfigObservedAtMonoNs, uintValue(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "config", "observed_at", "pair_span_ns"}) {
		p.SourcesConfigObservedAtPairSpanNs = append(p.SourcesConfigObservedAtPairSpanNs, uintValue(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "config", "parameters", "$count"}) {
		p.SourcesConfigParametersCount = append(p.SourcesConfigParametersCount, uintValue(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "config", "parameters", "*", "name"}) {
		p.SourcesConfigParametersName = append(p.SourcesConfigParametersName, stringValue(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "config", "parameters", "*", "value"}) {
		p.SourcesConfigParametersValue = append(p.SourcesConfigParametersValue, uintValue(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "config", "parameters", "*", "source"}) {
		p.SourcesConfigParametersSource = append(p.SourcesConfigParametersSource, stringValue(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "config", "detail_gap"}) {
		p.SourcesConfigDetailGap = append(p.SourcesConfigDetailGap, stringValue(v))
	}

	for _, v := range leaves(d, []string{"sources", "*", "continuity_reason"}) {
		p.SourcesContinuityReason = append(p.SourcesContinuityReason, stringValue(v))
	}

	v152 := first(d, []string{"classifiers", "$count"})

	p.ClassifiersCount = uintValue(v152)
	for _, v := range leaves(d, []string{"classifiers", "*", "interface_id"}) {
		p.ClassifiersInterfaceId = append(p.ClassifiersInterfaceId, stringValue(v))
	}

	for _, v := range leaves(d, []string{"classifiers", "*", "direction"}) {
		p.ClassifiersDirection = append(p.ClassifiersDirection, stringValue(v))
	}

	for _, v := range leaves(d, []string{"classifiers", "*", "observed_at", "unix_ns"}) {
		p.ClassifiersObservedAtUnixNs = append(p.ClassifiersObservedAtUnixNs, uintValue(v))
	}

	for _, v := range leaves(d, []string{"classifiers", "*", "observed_at", "mono_ns"}) {
		p.ClassifiersObservedAtMonoNs = append(p.ClassifiersObservedAtMonoNs, uintValue(v))
	}

	for _, v := range leaves(d, []string{"classifiers", "*", "observed_at", "pair_span_ns"}) {
		p.ClassifiersObservedAtPairSpanNs = append(p.ClassifiersObservedAtPairSpanNs, uintValue(v))
	}

	for _, v := range leaves(d, []string{"classifiers", "*", "status"}) {
		p.ClassifiersStatus = append(p.ClassifiersStatus, stringValue(v))
	}

	for _, v := range leaves(d, []string{"classifiers", "*", "default_class_source_id"}) {
		p.ClassifiersDefaultClassSourceId = append(p.ClassifiersDefaultClassSourceId, stringValue(v))
		p.ClassifiersDefaultClassSourceIdMissing = append(p.ClassifiersDefaultClassSourceIdMissing, missing(v))
	}

	for _, v := range leaves(d, []string{"classifiers", "*", "rules", "$count"}) {
		p.ClassifiersRulesCount = append(p.ClassifiersRulesCount, uintValue(v))
	}

	for _, v := range leaves(d, []string{"classifiers", "*", "rules", "*", "priority"}) {
		p.ClassifiersRulesPriority = append(p.ClassifiersRulesPriority, uintValue(v))
	}

	for _, v := range leaves(d, []string{"classifiers", "*", "rules", "*", "protocol"}) {
		p.ClassifiersRulesProtocol = append(p.ClassifiersRulesProtocol, stringValue(v))
	}

	for _, v := range leaves(d, []string{"classifiers", "*", "rules", "*", "selector", "kind"}) {
		p.ClassifiersRulesSelectorKind = append(p.ClassifiersRulesSelectorKind, stringValue(v))
	}

	for _, v := range leaves(d, []string{"classifiers", "*", "rules", "*", "selector", "address_field"}) {
		p.ClassifiersRulesSelectorAddressField = append(p.ClassifiersRulesSelectorAddressField, stringValue(v))
	}

	for _, v := range leaves(d, []string{"classifiers", "*", "rules", "*", "selector", "cidr"}) {
		p.ClassifiersRulesSelectorCidr = append(p.ClassifiersRulesSelectorCidr, stringValue(v))
	}

	for _, v := range leaves(d, []string{"classifiers", "*", "rules", "*", "action", "kind"}) {
		p.ClassifiersRulesActionKind = append(p.ClassifiersRulesActionKind, stringValue(v))
	}

	for _, v := range leaves(d, []string{"classifiers", "*", "rules", "*", "action", "source_id"}) {
		p.ClassifiersRulesActionSourceId = append(p.ClassifiersRulesActionSourceId, stringValue(v))
	}

	for _, v := range leaves(d, []string{"classifiers", "*", "rules", "*", "action", "interface_id"}) {
		p.ClassifiersRulesActionInterfaceId = append(p.ClassifiersRulesActionInterfaceId, stringValue(v))
	}

	v170 := first(d, []string{"resource_service_version"})
	p.ServiceVersion = stringValue(v170)

	return p
}
func decodeNetworkSamples(d map[string]any, envelope *telemetry.Envelope) *pb.NetworkSamples {
	p := &pb.NetworkSamples{Envelope: envelope}
	v3 := first(d, []string{"contract_version"})
	p.ContractVersion = stringValue(v3)
	v4 := first(d, []string{"window_seq"})
	p.WindowSeq = uintValue(v4)
	v5 := first(d, []string{"window_start_mono_ns"})
	p.WindowStartMonoNs = uintValue(v5)
	v6 := first(d, []string{"window_end_mono_ns"})
	p.WindowEndMonoNs = uintValue(v6)
	v7 := first(d, []string{"start_anchor", "unix_ns"})
	p.StartAnchorUnixNs = uintValue(v7)
	v8 := first(d, []string{"start_anchor", "mono_ns"})
	p.StartAnchorMonoNs = uintValue(v8)
	v9 := first(d, []string{"start_anchor", "pair_span_ns"})
	p.StartAnchorPairSpanNs = uintValue(v9)
	v10 := first(d, []string{"anchor", "unix_ns"})
	p.AnchorUnixNs = uintValue(v10)
	v11 := first(d, []string{"anchor", "mono_ns"})
	p.AnchorMonoNs = uintValue(v11)
	v12 := first(d, []string{"anchor", "pair_span_ns"})
	p.AnchorPairSpanNs = uintValue(v12)
	v13 := first(d, []string{"clock_continuity"})
	p.ClockContinuity = stringValue(v13)
	v14 := first(d, []string{"fragment_index"})
	p.FragmentIndex = uintValue(v14)
	v15 := first(d, []string{"fragment_count"})
	p.FragmentCount = uintValue(v15)
	v16 := first(d, []string{"source_results", "$count"})

	p.SourceResultsCount = uintValue(v16)
	for _, v := range leaves(d, []string{"source_results", "*", "source_id"}) {
		p.SourceResultsSourceId = append(p.SourceResultsSourceId, stringValue(v))
	}

	for _, v := range leaves(d, []string{"source_results", "*", "status"}) {
		p.SourceResultsStatus = append(p.SourceResultsStatus, stringValue(v))
	}

	for _, v := range leaves(d, []string{"source_results", "*", "expected_polls"}) {
		p.SourceResultsExpectedPolls = append(p.SourceResultsExpectedPolls, uintValue(v))
	}

	for _, v := range leaves(d, []string{"source_results", "*", "attempted_polls"}) {
		p.SourceResultsAttemptedPolls = append(p.SourceResultsAttemptedPolls, uintValue(v))
	}

	for _, v := range leaves(d, []string{"source_results", "*", "missed_polls"}) {
		p.SourceResultsMissedPolls = append(p.SourceResultsMissedPolls, uintValue(v))
	}

	for _, v := range leaves(d, []string{"source_results", "*", "reason"}) {
		p.SourceResultsReason = append(p.SourceResultsReason, stringValue(v))
	}

	v23 := first(d, []string{"observations", "$count"})

	p.ObservationsCount = uintValue(v23)
	for _, v := range leaves(d, []string{"observations", "*", "source_id"}) {
		p.ObservationsSourceId = append(p.ObservationsSourceId, stringValue(v))
	}

	for _, v := range leaves(d, []string{"observations", "*", "poll_seq"}) {
		p.ObservationsPollSeq = append(p.ObservationsPollSeq, uintValue(v))
	}

	for _, v := range leaves(d, []string{"observations", "*", "read_start_mono_ns"}) {
		p.ObservationsReadStartMonoNs = append(p.ObservationsReadStartMonoNs, uintValue(v))
	}

	for _, v := range leaves(d, []string{"observations", "*", "read_end_mono_ns"}) {
		p.ObservationsReadEndMonoNs = append(p.ObservationsReadEndMonoNs, uintValue(v))
	}

	for _, v := range leaves(d, []string{"observations", "*", "status"}) {
		p.ObservationsStatus = append(p.ObservationsStatus, stringValue(v))
	}

	for _, v := range leaves(d, []string{"observations", "*", "values", "$count"}) {
		p.ObservationsValuesCount = append(p.ObservationsValuesCount, uintValue(v))
	}

	for _, v := range leaves(d, []string{"observations", "*", "values", "*"}) {
		p.ObservationsValues = append(p.ObservationsValues, uintValue(v))
		p.ObservationsValuesMissing = append(p.ObservationsValuesMissing, missing(v))
	}

	v32 := first(d, []string{"resource_host_id"})
	p.HostId = stringValue(v32)
	v33 := first(d, []string{"resource_service_version"})
	p.ServiceVersion = stringValue(v33)

	return p
}
