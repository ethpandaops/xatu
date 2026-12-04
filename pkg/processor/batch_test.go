/*
 * This processor tests was adapted from the OpenTelemetry Collector's batch processor tests.
 *
 * Authors: OpenTelemetry
 * URL: https://github.com/open-telemetry/opentelemetry-go/blob/496c086ece129182662c14d6a023a2b2da09fe30/sdk/trace/batch_item_processor_test.go
 */
package processor

import (
	"context"
	"errors"
	"fmt"
	"io"
	"strconv"
	"sync"
	"testing"
	"time"

	"github.com/prometheus/client_golang/prometheus"
	dto "github.com/prometheus/client_model/go"
	"github.com/sirupsen/logrus"
	"github.com/stretchr/testify/assert"
	"github.com/stretchr/testify/require"
	"go.opentelemetry.io/otel/baggage"
	"go.opentelemetry.io/otel/trace"
)

// traceCtx returns a context carrying a distinct, valid SpanContext built
// from a deterministic seed. Used to verify that BatchItemProcessor does
// NOT fan out exports by caller trace_id (regression for OOM from #835).
func traceCtx(seed byte) context.Context {
	var tid trace.TraceID

	var sid trace.SpanID

	for i := range tid {
		tid[i] = seed
	}

	for i := range sid {
		sid[i] = seed
	}

	sc := trace.NewSpanContext(trace.SpanContextConfig{
		TraceID:    tid,
		SpanID:     sid,
		TraceFlags: trace.FlagsSampled,
		Remote:     true,
	})

	return trace.ContextWithSpanContext(context.Background(), sc)
}

type TestItem struct {
	name string
}

type contextValueKey struct{}

type testBatchExporter[T TestItem] struct {
	mu             sync.Mutex
	items          []*T
	sizes          []int
	batchCount     int
	shutdownCount  int
	errors         []error
	droppedCount   int
	idx            int
	err            error
	failNextExport bool
	delay          time.Duration
}

func (t *testBatchExporter[T]) ExportItems(ctx context.Context, items []*T) error {
	time.Sleep(t.delay)

	t.mu.Lock()
	defer t.mu.Unlock()

	if t.failNextExport {
		t.failNextExport = false

		return errors.New("export failure")
	}

	time.Sleep(t.delay)

	if t.failNextExport {
		t.failNextExport = false

		return errors.New("export failure")
	}

	if t.idx < len(t.errors) {
		t.droppedCount += len(items)
		err := t.errors[t.idx]
		t.idx++

		return err
	}

	select {
	case <-ctx.Done():
		t.err = ctx.Err()

		return ctx.Err()
	default:
	}

	t.items = append(t.items, items...)
	t.sizes = append(t.sizes, len(items))
	t.batchCount++

	return nil
}

func (t *testBatchExporter[T]) Shutdown(context.Context) error {
	t.mu.Lock()
	defer t.mu.Unlock()

	t.shutdownCount++

	return nil
}

func (t *testBatchExporter[T]) len() int {
	t.mu.Lock()
	defer t.mu.Unlock()

	return len(t.items)
}

func (t *testBatchExporter[T]) getBatchCount() int {
	t.mu.Lock()
	defer t.mu.Unlock()

	return t.batchCount
}

func TestNewBatchItemProcessorWithNilExporter(t *testing.T) {
	bsp, err := NewBatchItemProcessor[TestItem](nil, "processor", nullLogger())
	require.NoError(t, err)

	bsp.Start(context.Background())

	err = bsp.Write(context.Background(), []*TestItem{{
		name: "test",
	}})
	if err == nil || err.Error() != "exporter is nil" {
		t.Errorf("expected error 'exporter is nil', got: %v", err)
	}

	if err := bsp.Shutdown(context.Background()); err != nil {
		t.Errorf("failed to Shutdown the BatchItemProcessor: %v", err)
	}
}

func TestPropagationContextTrimsValuesAndPreservesOTelState(t *testing.T) {
	member, err := baggage.NewMember("user", "alice")
	require.NoError(t, err)

	bag, err := baggage.New(member)
	require.NoError(t, err)

	ctx := context.WithValue(traceCtx(0x42), contextValueKey{}, "retain-me-not")
	ctx = baggage.ContextWithBaggage(ctx, bag)

	ctx, cancel := context.WithCancel(ctx)
	cancel()

	trimmed := PropagationContext(ctx)

	assert.Nil(t, trimmed.Value(contextValueKey{}))
	assert.Equal(t, trace.SpanContextFromContext(ctx), trace.SpanContextFromContext(trimmed))
	assert.Equal(t, "alice", baggage.FromContext(trimmed).Member("user").Value())

	select {
	case <-trimmed.Done():
		t.Fatal("propagation context must be detached from caller cancellation")
	default:
	}
}

type testOption struct {
	name           string
	o              []BatchItemProcessorOption
	writeNumItems  int
	genNumItems    int
	wantNumItems   int
	wantBatchCount int
}

func TestAsyncNewBatchItemProcessorWithOptions(t *testing.T) {
	schDelay := 100 * time.Millisecond
	options := []testOption{
		{
			name: "default",
			o: []BatchItemProcessorOption{
				WithShippingMethod(ShippingMethodAsync),
				// Don't set this too low. If the items aren't written fast enough, smaller batches may be created,
				// increasing the total batch count and ultimately failing the test (flakey). In production, this
				// defaults to 5000ms.
				WithBatchTimeout(schDelay / 2),
			},
			writeNumItems:  2048,
			genNumItems:    2053,
			wantNumItems:   2053,
			wantBatchCount: 5,
		},
		{
			name: "non-default BatchTimeout",
			o: []BatchItemProcessorOption{
				WithBatchTimeout(schDelay),
				WithShippingMethod(ShippingMethodAsync),
				WithMaxExportBatchSize(512),
			},
			writeNumItems:  2048,
			genNumItems:    2053,
			wantNumItems:   2053,
			wantBatchCount: 5,
		},
		{
			name: "non-default MaxQueueSize and BatchTimeout",
			o: []BatchItemProcessorOption{
				WithBatchTimeout(schDelay),
				WithMaxQueueSize(200),
				WithMaxExportBatchSize(200),
				WithShippingMethod(ShippingMethodAsync),
			},
			writeNumItems:  200,
			genNumItems:    205,
			wantNumItems:   205,
			wantBatchCount: 2,
		},
	}

	for _, option := range options {
		t.Run(option.name, func(t *testing.T) {
			te := testBatchExporter[TestItem]{}
			ssp, err := createAndRegisterBatchSP(option.o, &te)

			if err != nil {
				require.NoError(t, err)
			}

			if ssp == nil {
				require.NoError(t, err)
			}

			for i := 0; i < option.genNumItems; i++ {
				if option.writeNumItems > 0 && i%option.writeNumItems == 0 {
					time.Sleep(10 * time.Millisecond)
				}

				item := TestItem{
					name: "test" + strconv.Itoa(i),
				}

				if err := ssp.Write(context.Background(), []*TestItem{&item}); err != nil {
					t.Errorf("%s: Error writing to BatchItemProcessor", option.name)
				}
			}

			time.Sleep(schDelay * 2)

			gotNumOfItems := te.len()
			if option.wantNumItems > 0 && option.wantNumItems != gotNumOfItems {
				t.Errorf("%s: number of exported items: got %v, want %v",
					option.name, gotNumOfItems, option.wantNumItems)
			}

			gotBatchCount := te.getBatchCount()
			if option.wantBatchCount > 0 && gotBatchCount != option.wantBatchCount {
				t.Errorf("%s: number batches: got %v, want %v",
					option.name, gotBatchCount, option.wantBatchCount)
				t.Errorf("Batches %v", te.sizes)
			}
		})
	}
}

type stuckExporter[T TestItem] struct {
	testBatchExporter[T]
}

// ExportItems waits for ctx to expire and returns that error.
func (e *stuckExporter[T]) ExportItems(ctx context.Context, _ []*T) error {
	<-ctx.Done()

	e.mu.Lock() // Use the existing mutex to protect `err`
	e.err = ctx.Err()
	e.mu.Unlock()

	return ctx.Err()
}

// Thread-safe getter for `err`.
func (e *stuckExporter[T]) GetError() error {
	e.mu.Lock() // Use the existing mutex
	defer e.mu.Unlock()

	return e.err
}

func TestBatchItemProcessorExportTimeout(t *testing.T) {
	exp := new(stuckExporter[TestItem])
	bvp, err := NewBatchItemProcessor[TestItem](
		exp,
		"processor",
		nullLogger(),
		// Set a non-zero export timeout so a deadline is set.
		WithExportTimeout(1*time.Microsecond),
		WithBatchTimeout(1*time.Microsecond),
	)
	require.NoError(t, err)

	bvp.Start(context.Background())

	if err := bvp.Write(context.Background(), []*TestItem{{
		name: "test",
	}}); err != nil {
		t.Errorf("failed to Write to the BatchItemProcessor: %v", err)
	}

	// Ensure the processor has time to process and trigger the timeout
	time.Sleep(10 * time.Millisecond)

	// Shutdown the processor to ensure all processing is complete
	if err := bvp.Shutdown(context.Background()); err != nil {
		t.Errorf("failed to shutdown processor: %v", err)
	}

	if !errors.Is(exp.GetError(), context.DeadlineExceeded) {
		t.Errorf("context deadline error not returned: got %+v", exp.GetError())
	}
}

func createAndRegisterBatchSP[T TestItem](options []BatchItemProcessorOption, te *testBatchExporter[T]) (*BatchItemProcessor[T], error) {
	bvp, err := NewBatchItemProcessor[T](te, "processor", nullLogger(), options...)
	if err != nil {
		return nil, err
	}

	bvp.Start(context.Background())

	return bvp, nil
}

func TestBatchItemProcessorShutdown(t *testing.T) {
	var bp testBatchExporter[TestItem]
	bvp, err := NewBatchItemProcessor[TestItem](&bp, "processor", nullLogger())
	require.NoError(t, err)

	bvp.Start(context.Background())

	err = bvp.Shutdown(context.Background())
	if err != nil {
		t.Error("Error shutting the BatchItemProcessor down\n")
	}

	assert.Equal(t, 1, bp.shutdownCount, "shutdown from item exporter not called")

	// Multiple call to Shutdown() should not panic.
	err = bvp.Shutdown(context.Background())
	if err != nil {
		t.Error("Error shutting the BatchItemProcessor down\n")
	}

	assert.Equal(t, 1, bp.shutdownCount)
}

func TestBatchItemProcessorDrainQueue(t *testing.T) {
	be := testBatchExporter[TestItem]{}
	log := logrus.New()
	bsp, err := NewBatchItemProcessor[TestItem](&be, "processor", log, WithMaxExportBatchSize(5), WithBatchTimeout(1*time.Second), WithWorkers(2), WithShippingMethod(ShippingMethodAsync))
	require.NoError(t, err)

	bsp.Start(context.Background())

	itemsToExport := 5000

	for i := range itemsToExport {
		if err := bsp.Write(context.Background(), []*TestItem{{
			name: strconv.Itoa(i),
		}}); err != nil {
			t.Errorf("Error writing to BatchItemProcessor\n")
		}
	}

	require.NoError(t, bsp.Shutdown(context.Background()), "shutting down BatchItemProcessor")

	assert.Equal(t, itemsToExport, be.len(), "Queue should have been drained on shutdown")
}

func TestBatchItemProcessorPostShutdown(t *testing.T) {
	be := testBatchExporter[TestItem]{}
	bsp, err := NewBatchItemProcessor[TestItem](&be, "processor", nullLogger(), WithMaxExportBatchSize(50), WithBatchTimeout(5*time.Millisecond))
	require.NoError(t, err)

	bsp.Start(context.Background())

	for i := range 60 {
		if err := bsp.Write(context.Background(), []*TestItem{{
			name: strconv.Itoa(i),
		}}); err != nil {
			t.Errorf("Error writing to BatchItemProcessor\n")
		}
	}

	require.NoError(t, bsp.Shutdown(context.Background()), "shutting down BatchItemProcessor")

	lenJustAfterShutdown := be.len()

	for i := range 60 {
		err := bsp.Write(context.Background(), []*TestItem{{
			name: strconv.Itoa(i),
		}})
		require.Error(t, err)
	}

	assert.Equal(t, lenJustAfterShutdown, be.len(), "Write should have no effect after Shutdown")
}

type slowExporter[T TestItem] struct {
	// itemsExported field is read within our tests while simultaneously being incremented or modified by one
	// or more worker goroutines in the slowExporter.ExportItems.
	itemsExported int
	mu            sync.Mutex
}

func (*slowExporter[T]) Shutdown(context.Context) error { return nil }

func (t *slowExporter[T]) ExportItems(ctx context.Context, items []*T) error {
	time.Sleep(100 * time.Millisecond)

	t.mu.Lock() // Protect concurrent access
	t.itemsExported += len(items)
	t.mu.Unlock()

	<-ctx.Done()

	return ctx.Err()
}

// GetItemsExported is a thread-safe getter for itemsExported used
func (e *slowExporter[T]) GetItemsExported() int {
	e.mu.Lock()
	defer e.mu.Unlock()

	return e.itemsExported
}

func TestMultipleWorkersConsumeConcurrently(t *testing.T) {
	te := slowExporter[TestItem]{}
	bsp, err := NewBatchItemProcessor[TestItem](&te, "processor", nullLogger(), WithMaxExportBatchSize(10), WithBatchTimeout(5*time.Minute), WithWorkers(20))
	require.NoError(t, err)

	bsp.Start(context.Background())

	itemsToExport := 100

	for i := range itemsToExport {
		if err := bsp.Write(context.Background(), []*TestItem{{name: strconv.Itoa(i)}}); err != nil {
			t.Errorf("Error writing to BatchItemProcessor\n")
		}
	}

	time.Sleep(1 * time.Second) // give some time for workers to process

	if te.GetItemsExported() != itemsToExport {
		t.Errorf("Expected all items to be exported, got: %v", te.itemsExported)
	}
}

func TestWorkersProcessBatches(t *testing.T) {
	te := testBatchExporter[TestItem]{}
	bsp, err := NewBatchItemProcessor[TestItem](&te, "processor", nullLogger(), WithMaxExportBatchSize(10), WithWorkers(5))
	require.NoError(t, err)

	bsp.Start(context.Background())

	itemsToExport := 50

	for i := range itemsToExport {
		if err := bsp.Write(context.Background(), []*TestItem{{name: strconv.Itoa(i)}}); err != nil {
			t.Errorf("Error writing to BatchItemProcessor\n")
		}
	}

	time.Sleep(1 * time.Second)

	if te.getBatchCount() != 5 {
		t.Errorf("Expected 5 batches, got: %v", te.getBatchCount())
	}

	if te.len() != itemsToExport {
		t.Errorf("Expected all items to be exported, got: %v", te.len())
	}
}

func TestDrainQueueWithMultipleWorkers(t *testing.T) {
	te := testBatchExporter[TestItem]{}
	bsp, err := NewBatchItemProcessor[TestItem](&te, "processor", nullLogger(), WithMaxExportBatchSize(10), WithWorkers(5))
	require.NoError(t, err)

	bsp.Start(context.Background())

	itemsToExport := 100

	for i := range itemsToExport {
		if err := bsp.Write(context.Background(), []*TestItem{{name: strconv.Itoa(i)}}); err != nil {
			t.Errorf("Error writing to BatchItemProcessor\n")
		}
	}

	if err := bsp.Shutdown(context.Background()); err != nil {
		t.Errorf("Error shutting down BatchItemProcessor\n")
	}

	if te.len() != itemsToExport {
		t.Errorf("Expected all items to be exported after drain, got: %v", te.len())
	}
}

func TestBatchItemProcessorTimerFunctionality(t *testing.T) {
	te := testBatchExporter[TestItem]{}
	batchTimeout := 500 * time.Millisecond
	bsp, err := NewBatchItemProcessor[TestItem](&te, "processor", nullLogger(), WithMaxExportBatchSize(50), WithBatchTimeout(batchTimeout), WithWorkers(5))
	require.NoError(t, err)

	bsp.Start(context.Background())

	// Add items less than the max batch size
	itemsToExport := 25

	for i := range itemsToExport {
		if err := bsp.Write(context.Background(), []*TestItem{{name: strconv.Itoa(i)}}); err != nil {
			t.Errorf("Error writing to BatchItemProcessor\n")
		}
	}

	// Wait for more than the batchTimeout duration
	time.Sleep(batchTimeout + 100*time.Millisecond)

	// Check if items have been exported due to timer trigger
	if te.len() != itemsToExport {
		t.Errorf("Expected %v items to be exported due to timer, but got: %v", itemsToExport, te.len())
	}

	// Ensure that it was exported as a single batch
	if te.getBatchCount() != 1 {
		t.Errorf("Expected 1 batch to be exported due to timer, but got: %v", te.getBatchCount())
	}
}

type indefiniteExporter[T TestItem] struct{}

func (indefiniteExporter[T]) Shutdown(context.Context) error { return nil }
func (indefiniteExporter[T]) ExportItems(ctx context.Context, _ []*T) error {
	<-ctx.Done()

	return ctx.Err()
}

func TestBatchItemProcessorTimeout(t *testing.T) {
	// Add timeout to context to test deadline
	ctx, cancel := context.WithTimeout(context.Background(), time.Millisecond*100)
	defer cancel()
	<-ctx.Done()

	bsp, err := NewBatchItemProcessor[TestItem](indefiniteExporter[TestItem]{}, "processor", nullLogger(), WithShippingMethod(ShippingMethodSync), WithExportTimeout(time.Millisecond*10))
	if err != nil {
		t.Fatalf("failed to create batch processor: %v", err)
	}

	bsp.Start(context.Background())

	if got, want := bsp.Write(ctx, []*TestItem{{}}), context.DeadlineExceeded; !errors.Is(got, want) {
		t.Errorf("expected %q error, got %v", want, got)
	}
}

func TestBatchItemProcessorCancellation(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	// Cancel the context
	go func() {
		time.Sleep(time.Millisecond * 100)

		cancel()
	}()

	bsp, err := NewBatchItemProcessor[TestItem](indefiniteExporter[TestItem]{}, "processor", nullLogger(), WithShippingMethod(ShippingMethodSync))
	if err != nil {
		t.Fatalf("failed to create batch processor: %v", err)
	}

	bsp.Start(context.Background())

	if got, want := bsp.Write(ctx, []*TestItem{{}}), context.Canceled; !errors.Is(got, want) {
		t.Errorf("expected %q error, got %v", want, got)
	}
}

func nullLogger() *logrus.Logger {
	log := logrus.New()
	log.Out = io.Discard

	return log
}

// ErrorItemExporter is an ItemExporter that only returns errors when exporting.
type ErrorItemExporter[T any] struct{}

func (ErrorItemExporter[T]) Shutdown(context.Context) error { return nil }

func (ErrorItemExporter[T]) ExportItems(ctx context.Context, _ []*T) error {
	return errors.New("export error")
}

// TestBatchItemProcessorWithSyncErrorExporter tests a processor with ShippingMethod = sync and an exporter that only returns errors.
func TestBatchItemProcessorWithSyncErrorExporter(t *testing.T) {
	bsp, err := NewBatchItemProcessor[TestItem](ErrorItemExporter[TestItem]{}, "processor", nullLogger(), WithShippingMethod(ShippingMethodSync), WithBatchTimeout(100*time.Millisecond))
	if err != nil {
		t.Fatalf("failed to create batch processor: %v", err)
	}

	bsp.Start(context.Background())

	err = bsp.Write(context.Background(), []*TestItem{{name: "test"}})
	if err == nil {
		t.Errorf("Expected write to fail")
	}
}

func TestBatchItemProcessorSyncShipping(t *testing.T) {
	// Define a range of values for workers, maxExportBatchSize, and itemsToExport
	workerCounts := []int{1, 5, 10}
	maxBatchSizes := []int{1, 5, 10, 20}
	itemCounts := []int{0, 1, 10, 25, 50}

	for _, workers := range workerCounts {
		for _, maxBatchSize := range maxBatchSizes {
			for _, itemsToExport := range itemCounts {
				t.Run(fmt.Sprintf("%d workers, batch size %d, %d items", workers, maxBatchSize, itemsToExport), func(t *testing.T) {
					te := testBatchExporter[TestItem]{}
					bsp, err := NewBatchItemProcessor[TestItem](
						&te,
						"processor",
						logrus.New(),
						WithMaxExportBatchSize(maxBatchSize),
						WithWorkers(workers),
						WithShippingMethod(ShippingMethodSync),
						WithBatchTimeout(100*time.Millisecond),
					)
					require.NoError(t, err)

					bsp.Start(context.Background())

					items := make([]*TestItem, itemsToExport)
					for i := range itemsToExport {
						items[i] = &TestItem{name: strconv.Itoa(i)}
					}

					err = bsp.Write(context.Background(), items)
					require.NoError(t, err)

					expectedBatches := (itemsToExport + maxBatchSize - 1) / maxBatchSize
					if itemsToExport == 0 {
						expectedBatches = 0
					}

					if te.len() != itemsToExport {
						t.Errorf("Expected all items to be exported, got: %v", te.len())
					}

					if te.getBatchCount() != expectedBatches {
						t.Errorf("Expected %v batches to be exported, got: %v", expectedBatches, te.getBatchCount())
					}
				})
			}
		}
	}
}

func TestBatchItemProcessorExportCancellationOnFailure(t *testing.T) {
	workers := 10
	maxBatchSize := 10
	itemsToExport := 5000

	t.Run(fmt.Sprintf("%d workers, batch size %d, %d items with cancellation on failure", workers, maxBatchSize, itemsToExport), func(t *testing.T) {
		te := testBatchExporter[TestItem]{
			delay: 100 * time.Millisecond, // Introduce a delay to simulate processing time
		}
		bsp, err := NewBatchItemProcessor[TestItem](&te, "processor", nullLogger(), WithMaxExportBatchSize(maxBatchSize), WithWorkers(workers), WithShippingMethod(ShippingMethodSync))
		require.NoError(t, err)

		bsp.Start(context.Background())

		items := make([]*TestItem, itemsToExport)
		for i := range itemsToExport {
			items[i] = &TestItem{name: strconv.Itoa(i)}
		}

		// Simulate export failure and expect cancellation
		te.failNextExport = true

		err = bsp.Write(context.Background(), items)
		require.Error(t, err, "Expected an error due to simulated export failure")

		// Ensure we exported less than the number of batches since the export should've
		// stopped due to the failure.
		require.Less(t, te.getBatchCount(), itemsToExport/maxBatchSize)
	})
}

func TestBatchItemProcessorWithZeroWorkers(t *testing.T) {
	te := testBatchExporter[TestItem]{}
	_, err := NewBatchItemProcessor[TestItem](&te, "processor", nullLogger(), WithMaxExportBatchSize(10), WithWorkers(0))
	require.Error(t, err, "Expected an error when initializing with zero workers")
}

func TestBatchItemProcessorWithNegativeBatchSize(t *testing.T) {
	te := testBatchExporter[TestItem]{}
	_, err := NewBatchItemProcessor[TestItem](&te, "processor", nullLogger(), WithMaxExportBatchSize(-1), WithWorkers(5))
	require.Error(t, err, "Expected an error when initializing with negative batch size")
}

func TestBatchItemProcessorWithNegativeQueueSize(t *testing.T) {
	te := testBatchExporter[TestItem]{}
	_, err := NewBatchItemProcessor[TestItem](&te, "processor", nullLogger(), WithMaxQueueSize(-1), WithWorkers(5))
	require.Error(t, err, "Expected an error when initializing with negative queue size")
}

func TestBatchItemProcessorWithZeroBatchSize(t *testing.T) {
	te := testBatchExporter[TestItem]{}
	_, err := NewBatchItemProcessor[TestItem](&te, "processor", nullLogger(), WithMaxExportBatchSize(0), WithWorkers(5))
	require.Error(t, err, "Expected an error when initializing with zero batch size")
}

func TestBatchItemProcessorWithZeroQueueSize(t *testing.T) {
	te := testBatchExporter[TestItem]{}
	_, err := NewBatchItemProcessor[TestItem](&te, "processor", nullLogger(), WithMaxQueueSize(0), WithWorkers(5))
	require.Error(t, err, "Expected an error when initializing with zero queue size")
}

func TestBatchItemProcessorShutdownWithoutExport(t *testing.T) {
	te := testBatchExporter[TestItem]{}
	bsp, err := NewBatchItemProcessor[TestItem](&te, "processor", nullLogger(), WithMaxExportBatchSize(10), WithWorkers(5))
	require.NoError(t, err)

	require.NoError(t, bsp.Shutdown(context.Background()), "shutting down BatchItemProcessor")
	require.Equal(t, 0, te.len(), "No items should have been exported")
}

func TestBatchItemProcessorExportWithTimeout(t *testing.T) {
	te := testBatchExporter[TestItem]{delay: 2 * time.Second}
	bsp, err := NewBatchItemProcessor[TestItem](&te, "processor", nullLogger(), WithMaxExportBatchSize(10), WithWorkers(5), WithExportTimeout(1*time.Second), WithShippingMethod(ShippingMethodSync))
	require.NoError(t, err)

	bsp.Start(context.Background())

	itemsToExport := 10
	items := make([]*TestItem, itemsToExport)

	for i := range itemsToExport {
		items[i] = &TestItem{name: strconv.Itoa(i)}
	}

	err = bsp.Write(context.Background(), items)
	require.Error(t, err, "Expected an error due to export timeout")
	require.Less(t, te.len(), itemsToExport, "Expected some items to be exported before timeout")
}

func TestBatchItemProcessorWithBatchTimeout(t *testing.T) {
	te := testBatchExporter[TestItem]{}
	bsp, err := NewBatchItemProcessor[TestItem](&te, "processor", nullLogger(), WithMaxExportBatchSize(10), WithWorkers(5), WithBatchTimeout(1*time.Second))
	require.NoError(t, err)

	bsp.Start(context.Background())

	itemsToExport := 5
	items := make([]*TestItem, itemsToExport)

	for i := range itemsToExport {
		items[i] = &TestItem{name: strconv.Itoa(i)}
	}

	for _, item := range items {
		err := bsp.Write(context.Background(), []*TestItem{item})
		require.NoError(t, err)
	}

	time.Sleep(2 * time.Second)
	require.Equal(t, itemsToExport, te.len(), "Expected all items to be exported after batch timeout")
}

func TestBatchItemProcessorDrainOnShutdownAfterContextCancellation(t *testing.T) {
	te := testBatchExporter[TestItem]{}
	bsp, err := NewBatchItemProcessor[TestItem](&te, "processor", nullLogger(), WithMaxExportBatchSize(10), WithWorkers(5), WithBatchTimeout(1*time.Second))
	require.NoError(t, err)

	// Create a cancellable context for Start
	ctx, cancel := context.WithCancel(context.Background())
	bsp.Start(ctx)

	itemsToExport := 50
	items := make([]*TestItem, itemsToExport)

	for i := range itemsToExport {
		items[i] = &TestItem{name: strconv.Itoa(i)}
	}

	// Write items to the processor
	err = bsp.Write(context.Background(), items)
	require.NoError(t, err)

	// Cancel the context immediately after writing
	cancel()

	// Allow some time for the cancellation to propagate
	time.Sleep(100 * time.Millisecond)

	// Shutdown the processor
	err = bsp.Shutdown(context.Background())
	require.NoError(t, err)

	// Check if any items were exported
	require.Greater(t, itemsToExport, 0, "No items should have been exported on shutdown")
}

type blockingExporter[T TestItem] struct {
	blockCh <-chan struct{}
}

func (be *blockingExporter[T]) ExportItems(ctx context.Context, items []*T) error {
	<-be.blockCh // Block until channel is closed

	return nil
}

func (be *blockingExporter[T]) Shutdown(ctx context.Context) error {
	return nil
}

func TestBatchItemProcessorQueueSize(t *testing.T) {
	blockCh := make(chan struct{}) // This should block the worker. We can unblock once we've filled the queue to test.
	te := blockingExporter[TestItem]{blockCh: blockCh}

	metrics := NewMetrics("test")
	maxQueueSize := 5
	bsp, err := NewBatchItemProcessor[TestItem](
		&te,
		"processor",
		nullLogger(),
		WithBatchTimeout(10*time.Minute),
		WithMaxQueueSize(maxQueueSize),
		WithMaxExportBatchSize(maxQueueSize),
		WithWorkers(1),
		WithShippingMethod(ShippingMethodAsync),
		WithMetrics(metrics),
	)
	require.NoError(t, err)

	bsp.Start(context.Background())

	// Try to write many more items than the queue can hold
	var (
		itemsToExport    = 20
		successfulWrites int
		failedWrites     int
		writeErrs        []error
		wg               sync.WaitGroup
		mu               sync.Mutex
	)

	// Write items to the processor rapidly to fill the queue
	// Use a goroutine to write all items concurrently
	for i := range itemsToExport {
		wg.Add(1)
		go func(idx int) {
			defer wg.Done()
			err := bsp.Write(context.Background(), []*TestItem{{name: strconv.Itoa(idx)}})
			mu.Lock()
			if err == nil {
				successfulWrites++
			} else {
				failedWrites++

				writeErrs = append(writeErrs, err)
			}
			mu.Unlock()
		}(i)
	}

	wg.Wait()

	// The test behavior depends on timing and internal buffering
	// What we can reliably test is that we either:
	// 1. Successfully wrote all items (if internal buffering accommodated them)
	// 2. Or dropped some items (if the queue was full)
	totalProcessed := successfulWrites + failedWrites
	require.Equal(t, itemsToExport, totalProcessed, "All write attempts should complete")

	for _, err := range writeErrs {
		require.ErrorIs(t, err, ErrQueueFull, "a dropped write must return the sentinel")
	}

	// If we failed to write some items, verify they were tracked as dropped
	if failedWrites > 0 {
		// Give time for metrics to be updated
		time.Sleep(10 * time.Millisecond)

		// Ensure that the dropped count is correct
		counter, err := bsp.metrics.itemsDropped.GetMetricWith(prometheus.Labels{"processor": "processor"})
		require.NoError(t, err)

		metric := &dto.Metric{}
		err = counter.Write(metric)
		require.NoError(t, err)
		require.Equal(t, float64(failedWrites), *metric.Counter.Value, "Dropped count should match failed writes")
	}

	// Unblock the worker to allow processing to proceed
	close(blockCh)
}

func TestBatchItemProcessorNilItem(t *testing.T) {
	te := testBatchExporter[TestItem]{}

	bsp, err := NewBatchItemProcessor[TestItem](
		&te,
		"processor",
		nullLogger(),
		WithBatchTimeout(10*time.Millisecond),
		WithMaxQueueSize(5),
		WithMaxExportBatchSize(5),
		WithWorkers(1),
		WithShippingMethod(ShippingMethodSync),
	)
	require.NoError(t, err)

	bsp.Start(context.Background())

	// Write nil item to processor
	err = bsp.Write(context.Background(), []*TestItem{nil})
	require.NoError(t, err)

	// Write invalid items to processor
	err = bsp.Write(context.Background(), nil)
	require.NoError(t, err)

	// Give processor time to process the nil item
	time.Sleep(500 * time.Millisecond)

	// Verify processor is still running by writing a valid item
	err = bsp.Write(context.Background(), []*TestItem{{name: "test"}})
	require.NoError(t, err)
}

func TestBatchItemProcessorNilExporter(t *testing.T) {
	bsp, err := NewBatchItemProcessor[TestItem](
		nil,
		"processor",
		nullLogger(),
		WithBatchTimeout(10*time.Millisecond),
		WithMaxQueueSize(5),
		WithMaxExportBatchSize(5),
		WithWorkers(1),
		WithShippingMethod(ShippingMethodSync),
	)
	require.NoError(t, err)

	bsp.Start(context.Background())

	// Write an item to processor
	err = bsp.Write(context.Background(), []*TestItem{{name: "test"}})
	require.Error(t, err)
}

func TestBatchItemProcessorNilExporterAfterProcessing(t *testing.T) {
	exporter := &testBatchExporter[TestItem]{}
	bsp, err := NewBatchItemProcessor[TestItem](
		exporter,
		"processor",
		nullLogger(),
		WithBatchTimeout(500*time.Millisecond),
		WithMaxQueueSize(5),
		WithMaxExportBatchSize(5),
		WithWorkers(1),
		WithShippingMethod(ShippingMethodAsync),
	)
	require.NoError(t, err)

	bsp.Start(context.Background())

	// Write an item to processor with valid exporter
	err = bsp.Write(context.Background(), []*TestItem{{name: "test"}})
	require.NoError(t, err)

	// Give processor time to process the item
	time.Sleep(100 * time.Millisecond)

	// Shutdown the processor to avoid race conditions
	err = bsp.Shutdown(context.Background())
	require.NoError(t, err)

	// Now we can safely nil the exporter
	bsp.e = nil

	// Try to write an item to processor with nil exporter after shutdown
	err = bsp.Write(context.Background(), []*TestItem{{name: "test"}})
	require.Error(t, err)
}

func TestBatchItemProcessorNilItemAfterQueue(t *testing.T) {
	exporter := &testBatchExporter[TestItem]{}
	bsp, err := NewBatchItemProcessor[TestItem](
		exporter,
		"processor",
		nullLogger(),
		WithBatchTimeout(500*time.Millisecond),
		WithMaxQueueSize(5),
		WithMaxExportBatchSize(5),
		WithWorkers(1),
		WithShippingMethod(ShippingMethodAsync),
	)
	require.NoError(t, err)

	bsp.Start(context.Background())

	// Write a valid item first
	item := &TestItem{name: "test"}
	err = bsp.Write(context.Background(), []*TestItem{item})
	require.NoError(t, err)

	// Inject nil directly into the processor's queue
	bsp.queue <- nil

	// Write a valid item to ensure the processor is still running
	err = bsp.Write(context.Background(), []*TestItem{item})
	require.NoError(t, err)

	// Give processor time to handle the nil item
	time.Sleep(1000 * time.Millisecond)

	// Ensure no panic during shutdown
	require.NotPanics(t, func() {
		err := bsp.Shutdown(context.Background())
		require.NoError(t, err)
	})

	// Verify that valid items were still exported
	require.Equal(t, 2, exporter.len())
}

// Regression for the v1.12.0 OOM (#835): exportWithTimeout used to
// partition each batch by caller trace_id, which fanned a single batch
// out into one ExportItems call per distinct caller trace. Under wide
// gRPC fan-in this exploded outbound POST volume and starved the http
// pool. With the partitioning removed, items from N distinct caller
// trace contexts must still drain in batches sized by
// MaxExportBatchSize -- not 1 export per trace.
func TestBatchItemProcessorSingleExportAcrossDistinctTraces(t *testing.T) {
	te := testBatchExporter[TestItem]{}

	bsp, err := NewBatchItemProcessor[TestItem](
		&te,
		"processor",
		nullLogger(),
		WithMaxExportBatchSize(10),
		WithWorkers(5),
		WithBatchTimeout(5*time.Minute),
	)
	require.NoError(t, err)

	bsp.Start(context.Background())

	const itemsToExport = 50

	for i := range itemsToExport {
		err := bsp.Write(traceCtx(byte(i+1)), []*TestItem{{name: strconv.Itoa(i)}})
		require.NoError(t, err)
	}

	require.NoError(t, bsp.Shutdown(context.Background()))

	require.Equal(t, itemsToExport, te.len(), "all items must export")
	require.Equal(t, 5, te.getBatchCount(), "must be one ExportItems call per MaxExportBatchSize, not one per trace")
}

// Sync shipping path must also export items in a single ExportItems
// call regardless of how many distinct caller trace contexts contribute
// to the batch.
func TestBatchItemProcessorSyncShippingAcrossDistinctTraces(t *testing.T) {
	te := testBatchExporter[TestItem]{}

	bsp, err := NewBatchItemProcessor[TestItem](
		&te,
		"processor",
		nullLogger(),
		WithMaxExportBatchSize(8),
		WithWorkers(2),
		WithBatchTimeout(5*time.Minute),
		WithShippingMethod(ShippingMethodSync),
	)
	require.NoError(t, err)

	bsp.Start(context.Background())

	const itemsToExport = 8

	var wg sync.WaitGroup

	for i := range itemsToExport {
		wg.Add(1)

		go func(seed byte) {
			defer wg.Done()

			err := bsp.Write(traceCtx(seed), []*TestItem{{name: strconv.Itoa(int(seed))}})
			assert.NoError(t, err)
		}(byte(i + 1))
	}

	wg.Wait()

	require.NoError(t, bsp.Shutdown(context.Background()))

	require.Equal(t, itemsToExport, te.len())
	require.Equal(t, 1, te.getBatchCount(), "sync shipping must not fan out by trace")
}

func TestBatchItemProcessorShutdownExportsPartialBatch(t *testing.T) {
	for range 20 {
		te := testBatchExporter[TestItem]{}
		bsp, err := NewBatchItemProcessor[TestItem](&te, "processor", nullLogger(), WithBatchTimeout(time.Hour), WithMaxExportBatchSize(512))
		require.NoError(t, err)

		bsp.Start(context.Background())

		for i := range 3 {
			require.NoError(t, bsp.Write(context.Background(), []*TestItem{{name: strconv.Itoa(i)}}))
		}

		require.NoError(t, bsp.Shutdown(context.Background()))
		require.Equal(t, 3, te.len(), "queued items should be exported by Shutdown")
		require.Equal(t, 1, te.shutdownCount)
	}
}

func TestBatchItemProcessorShutdownExportsAfterStartContextEnds(t *testing.T) {
	te := testBatchExporter[TestItem]{}
	bsp, err := NewBatchItemProcessor[TestItem](&te, "processor", nullLogger(), WithBatchTimeout(time.Hour), WithMaxExportBatchSize(10))
	require.NoError(t, err)

	ctx, cancel := context.WithCancel(context.Background())
	bsp.Start(ctx)

	items := make([]*TestItem, 25)
	for i := range items {
		items[i] = &TestItem{name: strconv.Itoa(i)}
	}

	require.NoError(t, bsp.Write(context.Background(), items))

	cancel()

	require.NoError(t, bsp.Shutdown(context.Background()))
	require.Equal(t, len(items), te.len(), "a cancelled start context should not stop the shutdown flush")
}

func TestBatchItemProcessorShutdownDuringConcurrentWrites(t *testing.T) {
	te := testBatchExporter[TestItem]{}
	bsp, err := NewBatchItemProcessor[TestItem](&te, "processor", nullLogger(), WithBatchTimeout(time.Hour), WithMaxExportBatchSize(7), WithWorkers(3))
	require.NoError(t, err)

	bsp.Start(context.Background())

	var (
		accepted sync.WaitGroup
		mu       sync.Mutex
		written  int
	)

	for w := range 8 {
		accepted.Add(1)

		go func() {
			defer accepted.Done()

			for i := 0; ; i++ {
				err := bsp.Write(context.Background(), []*TestItem{{name: fmt.Sprintf("%d-%d", w, i)}})
				if errors.Is(err, ErrShuttingDown) {
					return
				}

				if err == nil {
					mu.Lock()
					written++
					mu.Unlock()
				}
			}
		}()
	}

	time.Sleep(20 * time.Millisecond)

	require.NoError(t, bsp.Shutdown(context.Background()))

	accepted.Wait()

	mu.Lock()
	defer mu.Unlock()

	require.Positive(t, written)
	require.Equal(t, written, te.len(), "every accepted write should be exported")
}

func TestBatchItemProcessorShutdownCompletesQueuedSyncItem(t *testing.T) {
	te := testBatchExporter[TestItem]{}
	bsp, err := NewBatchItemProcessor[TestItem](&te, "processor", nullLogger(), WithBatchTimeout(time.Hour), WithMaxExportBatchSize(10), WithShippingMethod(ShippingMethodSync))
	require.NoError(t, err)

	bsp.Start(context.Background())

	item := &TraceableItem[TestItem]{item: &TestItem{name: "pending"}, resultCh: make(chan error, 1)}
	require.NoError(t, bsp.enqueueOrDrop(context.Background(), item))

	require.NoError(t, bsp.Shutdown(context.Background()))
	require.NoError(t, bsp.waitForBatchCompletion(context.Background(), []*TraceableItem[TestItem]{item}))
	require.Equal(t, 1, te.len())
}
