# Regenerates crates/clickhouse/src/route/generated from the migrated schema,
# as the routes CI job does. Requires docker.
.PHONY: clickhouse-routes
clickhouse-routes:
	docker compose up --detach --wait xatu-clickhouse-01 xatu-clickhouse-02
	cargo run --locked -p xatu --no-default-features -- migrate clickhouse --dsn clickhouse://default@localhost:9000/default
	cargo run --locked -p xatu-clickhouse-rowgen

.PHONY: docker
# Build the local xatu image.
docker:
	./hack/lighthouse.sh
	docker build -t ethpandaops/xatu:local .

# The protoc plugins buf.gen.yaml runs, pinned to the versions it used as
# buf.build remote plugins. Installed locally because the remote ones are rate
# limited, and being throttled half way through .proto-clickhouse used to leave
# pkg/proto/clickhouse without its generated Go.
.PHONY: .proto-tools
.proto-tools:
	go install google.golang.org/protobuf/cmd/protoc-gen-go@v1.34.2
	go install google.golang.org/grpc/cmd/protoc-gen-go-grpc@v1.5.1
	go install github.com/planetscale/vtprotobuf/cmd/protoc-gen-go-vtproto@v0.6.0

proto: .proto-tools .proto-clickhouse
	@echo "Buf generate:" ; \
	echo "-----------------" ; \
	for f in $$(find pkg/proto -type d); do \
		dir=$$(basename $$f); \
		if [[ $$dir == .* ]]; then \
			continue ; \
		fi ; \
		if [[ $$f == pkg/proto/clickhouse* ]]; then \
			continue ; \
		fi ; \
		echo "	→ $$f" && buf generate --path "$$f"; \
	done ; \
	echo "-----------------" ;

# Regenerates the typed ClickHouse read package (pkg/proto/clickhouse) from
# the migrations in deploy/migrations/clickhouse. Runs as part of make proto.
# Requires docker and buf.
#
# The generator writes into a temporary directory and the result is moved into
# place once it has succeeded, so a failure leaves the committed package as it
# was rather than deleting it and stopping.
.PHONY: .proto-clickhouse
.proto-clickhouse: .proto-tools
	docker compose up -d xatu-clickhouse-01 xatu-clickhouse-02 \
		xatu-clickhouse-zookeeper-01 xatu-clickhouse-zookeeper-02 xatu-clickhouse-zookeeper-03
	docker compose up xatu-clickhouse-migrator
	rm -rf pkg/proto/clickhouse/.generated
	mkdir -p pkg/proto/clickhouse/.generated
	docker run --rm --network xatu_xatu-net --user "$$(id -u):$$(id -g)" -v "$$(pwd):/workspace" \
		ethpandaops/clickhouse-proto-gen:0.0.32 \
		--config /workspace/deploy/clickhouse-proto-gen.yaml \
		--dsn "clickhouse://xatu-clickhouse-01:9000/default" \
		--out /workspace/pkg/proto/clickhouse/.generated
	@set -e; previous=$$(mktemp -d); trap 'rm -rf "$$previous"' EXIT; \
	cp pkg/proto/clickhouse/*.proto "$$previous"; \
	find pkg/proto/clickhouse -maxdepth 1 -type f \( -name '*.go' ! -name '*_test.go' -o -name '*.proto' \) -delete; \
	rm -rf pkg/proto/clickhouse/clickhouse; \
	cp -R pkg/proto/clickhouse/.generated/. pkg/proto/clickhouse/; \
	rm -rf pkg/proto/clickhouse/.generated; \
	python3 hack/clickhouse_query_tags.py stabilize "$$previous" pkg/proto/clickhouse
	cd pkg/proto/clickhouse && buf generate
	go build ./pkg/proto/clickhouse/...

# Sentry-logs development
.PHONY: sentry-logs-dev sentry-logs-build

sentry-logs-build:
	docker build -t ethpandaops/xatu-sentry-logs:local ./sentry-logs

sentry-logs-dev: sentry-logs-build
	@mkdir -p deploy/local/docker-compose/sentry-logs/logs
	docker compose up -d xatu-clickhouse-01 xatu-kafka xatu-server xatu-consumoor xatu-sentry-logs
	@echo ""
	@echo "Sentry-logs dev stack running."
	@echo ""
	@echo "Log file: deploy/local/docker-compose/sentry-logs/logs/geth.log"
	@echo "Sentry logs: docker logs -f xatu-sentry-logs"
	@echo "Query: docker exec xatu-clickhouse-01 clickhouse-client --query 'SELECT * FROM default.execution_block_metrics'"
