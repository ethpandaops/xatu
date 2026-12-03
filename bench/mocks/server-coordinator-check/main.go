// Command server-coordinator-check prints every xatu.Coordinator RPC response as protojson.
package main

import (
	"context"
	"flag"
	"fmt"
	"log"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/encoding/gzip"
	"google.golang.org/protobuf/encoding/protojson"
	"google.golang.org/protobuf/proto"

	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

var enrs = []string{
	"enr:-Iq4QCxbKw-XHdkvUcbd5-bJ8vEtyJr5jD3sg3XCwnkWXWwOEcuWWTrev8TnIcSsatTVd2LseQy1wH8u97vPGlxismiGAZerck1AgmlkgnY0gmlwhKdHDm2Jc2VjcDI1NmsxoQJJ3h8aUO3GJHv-bdvHtsQZ2OEisutelYfGjXO4lSg8BYN1ZHCCIzI",
	"enr:-MG4QGk5z8hpTrGM3uosvLuGmdL381IMXvmeBJBRxJUreV_cemmE-cJ6ftJRggPjM_tX6uhSEsO3mbqYpaSVTx4aYdYHh2F0dG5ldHOIAAAAAIABAACDY2djgYCEZXRoMpCBABMacJN1RAABAAAAAAAAgmlkgnY0gmlwhKdHDm2DbmZkhDafifeJc2VjcDI1NmsxoQN2BhqrvYI0XsXGaCnPcgLDwrwIL_szGrhtPGtb9_-AeYN0Y3CCIyiDdWRwgiMo",
	"enr:-Om4QEXRyeXzy_ck4VlL9DGnngByWxFESPO1-PFxyiFywmgELVAjJtUmgeAjdFefFN-ORW-pluJEyjNMKdz3ut8vWiwBh2F0dG5ldHOIAAAAAAAAAACDY2djgYCGY2xpZW5014hHcmFuZGluZY0xLjEuMS01NTkyM2I5hGV0aDKQgQATGnCTdUQAAQAAAAAAAIJpZIJ2NIJpcITRJl9qhHF1aWOCIymJc2VjcDI1NmsxoQI6n1m1LJzUDZKJSEQyRlOzLc9xVyCwVz3mLZLmxij-C4hzeW5jbmV0cwCDdGNwgiMog3VkcIIjKA",
	"enr:-PO4QGYLgcLYl9DA4MK-hsrhV4FGQwIHEyORJKnEJ0JkQja5DTWXNC5xqZ0OI_NZJsIu7eaf2GxqXPC7f3DVlIOa30ADh2F0dG5ldHOIAAAGAAAAAACDY2djgYCGY2xpZW502IpMaWdodGhvdXNljDcuMS4wLWJldGEuMIRldGgykIEAExpwk3VEAAEAAAAAAACCaWSCdjSCaXCEpFrLSoNuZmSENp-J94RxdWljgiMpiXNlY3AyNTZrMaEC-HAEr6PikSNtSPQj7LoDBjzA4lRhjKXzLZMkfPa6c1CIc3luY25ldHMAg3RjcIIjKIN1ZHCCIyg",
}

func show(name string, msg proto.Message, err error) {
	if err != nil {
		fmt.Printf("%s: error %v\n", name, err)

		return
	}

	b, _ := protojson.MarshalOptions{UseProtoNames: true}.Marshal(msg)
	fmt.Printf("%s: %s\n", name, b)
}

func main() {
	addr := flag.String("addr", "127.0.0.1:19120", "coordinator address")
	phase := flag.String("phase", "all", "write, read or all")
	flag.Parse()

	cc, err := grpc.NewClient(*addr, grpc.WithTransportCredentials(insecure.NewCredentials()))
	if err != nil {
		log.Fatal(err)
	}
	defer cc.Close()

	c := xatu.NewCoordinatorClient(cc)
	ctx := context.Background()
	gz := grpc.UseCompressor(gzip.Name)

	if *phase == "write" || *phase == "all" {
		r1, err := c.CreateNodeRecords(ctx, &xatu.CreateNodeRecordsRequest{NodeRecords: enrs}, gz)
		show("CreateNodeRecords", r1, err)

		_, err = c.CreateNodeRecords(ctx, &xatu.CreateNodeRecordsRequest{NodeRecords: []string{"enr:bogus"}})
		show("CreateNodeRecords(bogus)", &xatu.CreateNodeRecordsResponse{}, err)

		time.Sleep(6 * time.Second)

		r2, err := c.CreateExecutionNodeRecordStatus(ctx, &xatu.CreateExecutionNodeRecordStatusRequest{Status: &xatu.ExecutionNodeStatus{
			NodeRecord: enrs[0], Name: "Geth/v1.14.0", ProtocolVersion: 68, NetworkId: 990001, TotalDifficulty: "1",
			Head: []byte{1, 2, 3}, Genesis: []byte{4, 5, 6},
			ForkId:       &xatu.ExecutionNodeStatus_ForkID{Hash: []byte{0xde, 0xad, 0xbe, 0xef}, Next: 42},
			Capabilities: []*xatu.ExecutionNodeStatus_Capability{{Name: "eth", Version: 68}, {Name: "snap", Version: 1}},
		}})
		show("CreateExecutionNodeRecordStatus", r2, err)

		_, err = c.CreateExecutionNodeRecordStatus(ctx, &xatu.CreateExecutionNodeRecordStatusRequest{})
		show("CreateExecutionNodeRecordStatus(nil)", &xatu.CreateExecutionNodeRecordStatusResponse{}, err)

		r3, err := c.CreateConsensusNodeRecordStatus(ctx, &xatu.CreateConsensusNodeRecordStatusRequest{Status: &xatu.ConsensusNodeStatus{
			NodeRecord: enrs[1], Name: "Lighthouse", ForkDigest: []byte{1, 2, 3, 4}, NetworkId: 990001, Cgc: []byte{0x80},
			NodeId: "n1", PeerId: "p1", HeadSlot: []byte{9}, HeadRoot: []byte{8},
		}})
		show("CreateConsensusNodeRecordStatus", r3, err)

		r4, err := c.CreateConsensusNodeRecordStatuses(ctx, &xatu.CreateConsensusNodeRecordStatusesRequest{Statuses: []*xatu.ConsensusNodeStatus{
			{NodeRecord: enrs[2], Name: "Prysm", ForkDigest: []byte{1, 2, 3, 4}, NetworkId: 990001},
			{NodeRecord: enrs[3], Name: "Teku", ForkDigest: []byte{5, 6, 7, 8}, NetworkId: 990002, Cgc: []byte{4}},
		}})
		show("CreateConsensusNodeRecordStatuses", r4, err)

		r5, err := c.UpsertCannonLocation(ctx, &xatu.UpsertCannonLocationRequest{Location: &xatu.CannonLocation{
			NetworkId: "990001", Type: xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_VOLUNTARY_EXIT,
			Data: &xatu.CannonLocation_EthV2BeaconBlockVoluntaryExit{EthV2BeaconBlockVoluntaryExit: &xatu.CannonLocationEthV2BeaconBlockVoluntaryExit{
				BackfillingCheckpointMarker: &xatu.BackfillingCheckpointMarker{FinalizedEpoch: 100, BackfillEpoch: -1},
			}},
		}})
		show("UpsertCannonLocation", r5, err)

		r6, err := c.UpsertCannonLocation(ctx, &xatu.UpsertCannonLocationRequest{Location: &xatu.CannonLocation{
			NetworkId: "990001", Type: xatu.CannonType_EXECUTION_CANONICAL_BLOCK,
			Data: &xatu.CannonLocation_ExecutionCanonicalBlock{ExecutionCanonicalBlock: &xatu.CannonLocationExecutionCanonicalBlock{
				BackfillingBlockMarker: &xatu.BackfillingBlockMarker{FinalizedBlock: 123456, BackfillBlock: 7},
			}},
		}})
		show("UpsertCannonLocation(el)", r6, err)

		r7, err := c.UpsertRelayMonitorLocation(ctx, &xatu.UpsertRelayMonitorLocationRequest{Location: &xatu.RelayMonitorLocation{
			MetaNetworkName: "eqnet", MetaClientName: "eqclient", RelayName: "flashbots", Type: xatu.RelayMonitorType_RELAY_MONITOR_BID_TRACE,
			Data: &xatu.RelayMonitorLocation_BidTrace{BidTrace: &xatu.RelayMonitorLocationBidTrace{SlotMarker: &xatu.RelayMonitorSlotMarker{CurrentSlot: 777}}},
		}})
		show("UpsertRelayMonitorLocation", r7, err)
	}

	if *phase == "read" || *phase == "all" {
		r1, err := c.GetCannonLocation(ctx, &xatu.GetCannonLocationRequest{NetworkId: "990001", Type: xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_VOLUNTARY_EXIT})
		show("GetCannonLocation", r1, err)

		r2, err := c.GetCannonLocation(ctx, &xatu.GetCannonLocationRequest{NetworkId: "990001", Type: xatu.CannonType_EXECUTION_CANONICAL_BLOCK})
		show("GetCannonLocation(el)", r2, err)

		r3, err := c.GetCannonLocation(ctx, &xatu.GetCannonLocationRequest{NetworkId: "missing", Type: xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK})
		show("GetCannonLocation(missing)", r3, err)

		r4, err := c.GetRelayMonitorLocation(ctx, &xatu.GetRelayMonitorLocationRequest{
			MetaNetworkName: "eqnet", MetaClientName: "eqclient", RelayName: "flashbots", Type: xatu.RelayMonitorType_RELAY_MONITOR_BID_TRACE,
		})
		show("GetRelayMonitorLocation", r4, err)

		r5, err := c.GetDiscoveryExecutionNodeRecord(ctx, &xatu.GetDiscoveryExecutionNodeRecordRequest{NetworkIds: []uint64{990001}})
		show("GetDiscoveryExecutionNodeRecord", r5, err)

		r6, err := c.GetDiscoveryNodeRecord(ctx, &xatu.GetDiscoveryNodeRecordRequest{NetworkIds: []uint64{990001}, ForkIdHashes: [][]byte{{0xde, 0xad, 0xbe, 0xef}}})
		show("GetDiscoveryNodeRecord", r6, err)

		r7, err := c.GetDiscoveryConsensusNodeRecord(ctx, &xatu.GetDiscoveryConsensusNodeRecordRequest{NetworkIds: []uint64{990002}})
		show("GetDiscoveryConsensusNodeRecord", r7, err)

		r8, err := c.GetDiscoveryConsensusNodeRecord(ctx, &xatu.GetDiscoveryConsensusNodeRecordRequest{NetworkIds: []uint64{424242}})
		show("GetDiscoveryConsensusNodeRecord(none)", r8, err)

		r9, err := c.CoordinateExecutionNodeRecords(ctx, &xatu.CoordinateExecutionNodeRecordsRequest{
			ClientId: "eq-client", Limit: 10, NetworkIds: []uint64{990001}, Capabilities: []string{"eth/68"},
			NodeRecords: []*xatu.CoordinatedNodeRecord{{NodeRecord: enrs[3], Connected: true, ConnectionAttempts: 1}},
		})
		show("CoordinateExecutionNodeRecords", r9, err)

		r10, err := c.CoordinateConsensusNodeRecords(ctx, &xatu.CoordinateConsensusNodeRecordsRequest{
			ClientId: "eq-client", Limit: 10, NetworkIds: []uint64{990001, 990002},
		})
		show("CoordinateConsensusNodeRecords", r10, err)

		_, err = c.CoordinateConsensusNodeRecords(ctx, &xatu.CoordinateConsensusNodeRecordsRequest{})
		show("CoordinateConsensusNodeRecords(no client)", &xatu.CoordinateConsensusNodeRecordsResponse{}, err)

		r11, err := c.ListStalledExecutionNodeRecords(ctx, &xatu.ListStalledExecutionNodeRecordsRequest{PageSize: 10})
		show("ListStalledExecutionNodeRecords", r11, err)

		r12, err := c.ListStalledConsensusNodeRecords(ctx, &xatu.ListStalledConsensusNodeRecordsRequest{PageSize: 10})
		show("ListStalledConsensusNodeRecords", r12, err)
	}
}
