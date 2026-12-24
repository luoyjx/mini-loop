package httpapi

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"reflect"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/luoyjx/mini-loop/go/agent"
	"github.com/luoyjx/mini-loop/go/protocol"
)

// Test-only memory backing. Unused state seams are embedded; explicit journal
// and approval services prevent their use. No database/restart evidence claimed.
type httpCatchupStore struct {
	agent.StateStore
	mu       sync.Mutex
	rows     map[agent.SessionID]agent.SessionRecord
	messages map[agent.SessionID]map[agent.TranscriptEpoch][]protocol.Message
	events   map[agent.SessionID][]agent.SessionEventRecord
	loads    atomic.Int32
	onRead   func(context.Context) error
}

func newHTTPCatchupStore() *httpCatchupStore {
	return &httpCatchupStore{rows: map[agent.SessionID]agent.SessionRecord{}, messages: map[agent.SessionID]map[agent.TranscriptEpoch][]protocol.Message{}, events: map[agent.SessionID][]agent.SessionEventRecord{}}
}
func (s *httpCatchupStore) UpsertSession(_ context.Context, row agent.SessionRecord) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.rows[row.SessionID] = row.Clone()
	return nil
}
func (s *httpCatchupStore) AppendMessages(_ context.Context, id agent.SessionID, rows []protocol.Message, epoch agent.TranscriptEpoch) (int, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.messages[id] == nil {
		s.messages[id] = map[agent.TranscriptEpoch][]protocol.Message{}
	}
	for _, m := range rows {
		s.messages[id][epoch] = append(s.messages[id][epoch], protocol.Message{Role: m.Role, Content: m.Content.Clone()})
	}
	return len(s.messages[id][epoch]), nil
}
func (s *httpCatchupStore) MessageCount(_ context.Context, id agent.SessionID, epoch *agent.TranscriptEpoch) (int, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	selected := agent.TranscriptEpoch(1)
	if epoch != nil {
		selected = *epoch
	} else {
		for value := range s.messages[id] {
			if value > selected {
				selected = value
			}
		}
	}
	return len(s.messages[id][selected]), nil
}
func (s *httpCatchupStore) AppendEvent(_ context.Context, id agent.SessionID, row agent.SessionEventRecord) (agent.EventOrdinal, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.events[id] = append(s.events[id], row)
	return agent.EventOrdinal(len(s.events[id])), nil
}
func (s *httpCatchupStore) EventCursor(_ context.Context, id agent.SessionID) (agent.EventOrdinal, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return agent.EventOrdinal(len(s.events[id])), nil
}
func (s *httpCatchupStore) LoadEvents(ctx context.Context, id agent.SessionID, after agent.EventOrdinal, limit *int) ([]agent.SessionEventRecord, error) {
	s.loads.Add(1)
	s.mu.Lock()
	hook := s.onRead
	s.mu.Unlock()
	if hook != nil {
		if err := hook(ctx); err != nil {
			return nil, err
		}
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	out := []agent.SessionEventRecord{}
	for i, row := range s.events[id] {
		if agent.EventOrdinal(i+1) > after && (limit == nil || len(out) < *limit) {
			out = append(out, row)
		}
	}
	return out, nil
}
func (s *httpCatchupStore) AcquireLease(context.Context, agent.SessionID, agent.LeaseOwner, time.Duration) (bool, error) {
	return true, nil
}
func (s *httpCatchupStore) RenewLease(context.Context, agent.SessionID, agent.LeaseOwner, time.Duration) (bool, error) {
	return true, nil
}
func (s *httpCatchupStore) ReleaseLease(context.Context, agent.SessionID, agent.LeaseOwner) error {
	return nil
}
func catchupHTTP(t *testing.T) (*Server, *agent.ManagedSession, *httpCatchupStore) {
	t.Helper()
	store := newHTTPCatchupStore()
	journal, _ := agent.NewInMemoryActionJournal(agent.DefaultResultsRetained)
	broker, _ := agent.NewApprovalBroker(agent.ApprovalBrokerConfig{})
	manager, err := agent.NewSessionManager(agent.ManagerConfig{WorkspaceRoot: filepath.Join(t.TempDir(), "sessions"), Services: agent.ManagerServices{Provider: doneProvider{}, StateStore: store, ActionJournal: journal, Approvals: broker}})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		ctx, cancel := context.WithTimeout(context.Background(), time.Second)
		defer cancel()
		if err := manager.Stop(ctx); err != nil {
			t.Error(err)
		}
	})
	session, err := manager.Create(context.Background(), agent.CreateSessionRequest{Owner: "alice"})
	if err != nil {
		t.Fatal(err)
	}
	return testServer(t, Config{Manager: manager, Auth: tokenAuth(t), PingInterval: 5 * time.Millisecond}), session, store
}
func catchupFrames(t *testing.T, r io.Reader, end agent.EventSequence, envelope bool) []agent.EventSequence {
	t.Helper()
	scanner := bufio.NewScanner(r)
	got := []agent.EventSequence{}
	var id agent.EventSequence
	var name string
	for scanner.Scan() {
		line := scanner.Text()
		if strings.HasPrefix(line, "id:") {
			n, err := strconv.ParseUint(strings.TrimSpace(strings.TrimPrefix(line, "id:")), 10, 64)
			if err != nil {
				t.Fatal(err)
			}
			id = agent.EventSequence(n)
		}
		if strings.HasPrefix(line, "event:") {
			name = strings.TrimSpace(strings.TrimPrefix(line, "event:"))
		}
		if line == "" && id > 0 {
			if envelope && name != "agent_event" {
				t.Fatal(name)
			}
			got = append(got, id)
			if id == end {
				return got
			}
			id = 0
		}
	}
	t.Fatal("stream ended before target", end, got, scanner.Err())
	return nil
}
func TestObserveCatchupActualTCPWindowDedupAndLive(t *testing.T) {
	s, session, store := catchupHTTP(t)
	for i := 0; i < 50; i++ {
		if _, err := session.Run(context.Background(), fmt.Sprintf("turn %d", i)); err != nil {
			t.Fatal(err)
		}
	}
	store.mu.Lock()
	initial := append([]agent.SessionEventRecord(nil), store.events[session.ID()]...)
	store.mu.Unlock()
	if len(initial) <= 200 {
		t.Fatal("non-vacuity", len(initial))
	}
	var added []agent.SessionEventRecord
	store.onRead = func(ctx context.Context) error {
		// Once: admitting this turn reads the same store again.
		store.mu.Lock()
		store.onRead = nil
		store.mu.Unlock()
		_, err := session.Run(ctx, "during catch-up")
		store.mu.Lock()
		added = append([]agent.SessionEventRecord(nil), store.events[session.ID()][len(initial):]...)
		store.mu.Unlock()
		return err
	}
	server := httptest.NewServer(s)
	defer server.Close()
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	req, _ := http.NewRequestWithContext(ctx, "GET", server.URL+"/sessions/"+string(session.ID())+"/events?envelope=true&access_token=token-a", nil)
	req.Header.Set("Last-Event-ID", "5")
	response, err := server.Client().Do(req)
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	if response.StatusCode != 200 {
		t.Fatal(response.StatusCode)
	}
	want := []agent.EventSequence{}
	store.mu.Lock()
	for _, row := range store.events[session.ID()] {
		if row.Sequence > 5 {
			want = append(want, row.Sequence)
		}
	}
	store.mu.Unlock()
	if len(added) == 0 {
		t.Fatal("boundary did not emit")
	}
	got := catchupFrames(t, response.Body, want[len(want)-1], true)
	if !reflect.DeepEqual(got, want) {
		t.Fatal("gap/duplicate", got, want)
	}
	// After the window, live delivery must still work; queued window copies skip.
	if _, err := session.Run(context.Background(), "live after catch-up"); err != nil {
		t.Fatal(err)
	}
	records := session.Events()
	last := records[len(records)-1].Sequence
	live := catchupFrames(t, response.Body, last, true)
	if live[0] <= want[len(want)-1] {
		t.Fatal("queued duplicate", live)
	}
	cancel()
	response.Body.Close()
	wait(t, func() bool { return session.Info().Subscribers == 0 })
}
func TestObserveCatchupAdmissionFaultAndDisconnect(t *testing.T) {
	s, session, store := catchupHTTP(t)
	if _, err := session.Run(context.Background(), "seed"); err != nil {
		t.Fatal(err)
	}
	path := "/sessions/" + string(session.ID()) + "/events"
	for _, token := range []string{"", "token-b"} {
		r := httptest.NewRequest("GET", path, nil)
		r.Header.Set("Last-Event-ID", "1")
		if token != "" {
			r.Header.Set("Authorization", "Bearer "+token)
		}
		w := httptest.NewRecorder()
		s.ServeHTTP(w, r)
		if w.Code != 401 && w.Code != 404 {
			t.Fatal(w.Code)
		}
		if store.loads.Load() != 0 {
			t.Fatal("read before owner admission")
		}
	}
	store.onRead = func(context.Context) error { return errors.New("database private credential canary") }
	r := httptest.NewRequest("GET", path, nil)
	r.Header.Set("Authorization", "Bearer token-a")
	r.Header.Set("Last-Event-ID", "1")
	w := httptest.NewRecorder()
	s.ServeHTTP(w, r)
	if w.Code != 503 || strings.Contains(w.Body.String(), "canary") || strings.Contains(w.Header().Get("Content-Type"), "event-stream") {
		t.Fatal(w.Code, w.Body.String(), w.Header())
	}
	if session.Info().Subscribers != 0 || session.PersistenceStatus().Error != nil {
		t.Fatal("reader failure leaked/changed writer")
	}
	entered, finished := make(chan struct{}), make(chan struct{})
	store.onRead = func(ctx context.Context) error { close(entered); <-ctx.Done(); close(finished); return ctx.Err() }
	server := httptest.NewServer(s)
	defer server.Close()
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	req, _ := http.NewRequestWithContext(ctx, "GET", server.URL+path, nil)
	req.Header.Set("Authorization", "Bearer token-a")
	req.Header.Set("Last-Event-ID", "1")
	done := make(chan struct{})
	go func() {
		defer close(done)
		response, _ := server.Client().Do(req)
		if response != nil {
			response.Body.Close()
		}
	}()
	receive(t, entered)
	if _, err := session.Run(context.Background(), "writer during blocked read"); err != nil {
		t.Fatal(err)
	}
	cancel()
	receive(t, finished)
	receive(t, done)
	wait(t, func() bool { return session.Info().Subscribers == 0 })
}
func TestEventCursorActualPythonHeaders(t *testing.T) {
	var fixture struct {
		Cases []struct {
			Name, Header string
			IDs          []agent.EventSequence
			Count        int
			StreamError  *string `json:"stream_error"`
			Resets       []struct{ Reason agent.StreamResetReason }
		}
	}
	data, err := os.ReadFile("../testdata/python-event-catchup.json")
	if err != nil {
		t.Fatal(err)
	}
	if err = json.Unmarshal(data, &fixture); err != nil {
		t.Fatal(err)
	}
	for _, recipe := range fixture.Cases {
		if !strings.HasPrefix(recipe.Name, "header-") {
			continue
		}
		t.Run(recipe.Header, func(t *testing.T) {
			cursor := eventCursor(recipe.Header)
			start := agent.EventSequence(1)
			if cursor == math.MaxUint64 {
				// Ahead of anything issued: the stream says so and starts over.
				if len(recipe.Resets) != 1 || recipe.Resets[0].Reason != agent.ResetCursorAhead {
					t.Fatal(recipe.Resets)
				}
				cursor = 0
			} else if len(recipe.Resets) != 0 {
				t.Fatal("a cursor that is none, or in range, needs no notice", recipe.Resets)
			}
			if cursor == 0 {
				start = 51
			}
			want := []agent.EventSequence{}
			for i := start; i <= 250; i++ {
				if i > cursor {
					want = append(want, i)
				}
			}
			if !reflect.DeepEqual(want, recipe.IDs) {
				t.Fatal(cursor, want, recipe.IDs)
			}
			if recipe.StreamError != nil {
				t.Fatal(*recipe.StreamError)
			}
		})
	}
	for _, invalid := range []string{"+_5", "1_", "_1", "1_\u0660_", "184467440737095516160bad"} {
		if eventCursor(invalid) != 0 {
			t.Fatal(invalid)
		}
	}
	if eventCursor("\u2003+\u0661_\u0660\u2003") != 10 {
		t.Fatal("Python Unicode decimal/strip")
	}
}

// A resumed stream with a hole says so before the first event after it, in a
// frame without an id: the browser must keep the cursor it had.
func TestObserveAnnouncesAHole(t *testing.T) {
	s, session, _ := catchupHTTP(t)
	if _, err := session.Run(context.Background(), "seed"); err != nil {
		t.Fatal(err)
	}
	records := session.Events()
	server := httptest.NewServer(s)
	defer server.Close()
	for _, envelope := range []bool{false, true} {
		ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
		req, _ := http.NewRequestWithContext(ctx, "GET", server.URL+"/sessions/"+string(session.ID())+"/events?envelope="+strconv.FormatBool(envelope), nil)
		req.Header.Set("Authorization", "Bearer token-a")
		req.Header.Set("Last-Event-ID", "9999")
		response, err := server.Client().Do(req)
		if err != nil {
			t.Fatal(err)
		}
		reader := bufio.NewReader(response.Body)
		var frame []string
		for {
			line, err := reader.ReadString('\n')
			if err != nil {
				t.Fatal(err)
			}
			if line = strings.TrimSpace(line); line == "" {
				break
			}
			frame = append(frame, line)
		}
		name := "event: stream_reset"
		if envelope {
			name = "event: agent_event"
		}
		want := []string{name, `data: {"type":"stream_reset","session":"` + string(session.ID()) + `","reason":"cursor_ahead","cursor":9999}`}
		if !reflect.DeepEqual(frame, want) {
			t.Fatal(frame)
		}
		if got := catchupFrames(t, reader, records[len(records)-1].Sequence, envelope); got[0] != records[0].Sequence || len(got) != len(records) {
			t.Fatal(got)
		}
		cancel()
		response.Body.Close()
	}
	wait(t, func() bool { return session.Info().Subscribers == 0 })
}

// stallingWriter runs a hook inside the first frame's write, which is where a
// slow client holds the handler while the session keeps emitting.
type stallingWriter struct {
	*httptest.ResponseRecorder
	stall func()
	stop  func(written string)
}

func (w *stallingWriter) Write(data []byte) (int, error) {
	if stall := w.stall; stall != nil && strings.Contains(string(data), "data: ") {
		w.stall = nil
		stall()
	}
	n, err := w.ResponseRecorder.Write(data)
	w.stop(string(data))
	return n, err
}

func TestObserveTellsASlowClientWhereTheHoleIs(t *testing.T) {
	// The queue sheds its oldest: replayed events first, then live ones.
	observe := func(id agent.SessionID) *http.Request {
		return httptest.NewRequest("GET", "/sessions/"+string(id)+"/events?envelope=true", nil)
	}
	t.Run("live", func(t *testing.T) { slowClient(t, 1, agent.SubscriberQueueMax+50, observe) })
	t.Run("replayed", func(t *testing.T) { slowClient(t, 150, agent.SubscriberQueueMax-100, observe) })
	t.Run("own turn", func(t *testing.T) {
		slowClient(t, 0, agent.SubscriberQueueMax+50, func(id agent.SessionID) *http.Request {
			r := httptest.NewRequest("POST", "/sessions/"+string(id)+"/messages/stream", strings.NewReader(`{"message":"go"}`))
			r.Header.Set("Content-Type", "application/json")
			return r
		})
	})
}

func slowClient(t *testing.T, seed, more agent.EventSequence, request func(agent.SessionID) *http.Request) {
	s, session, _ := catchupHTTP(t)
	newest := func() agent.EventSequence {
		records := session.Events()
		if len(records) == 0 {
			return 0
		}
		return records[len(records)-1].Sequence
	}
	for newest() < seed {
		if _, err := session.Run(context.Background(), "seed"); err != nil {
			t.Fatal(err)
		}
	}
	seeded := newest()
	// Only against a hang: the turns take seconds, and many more under -race.
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Minute)
	defer cancel()
	var last agent.EventSequence
	w := &stallingWriter{ResponseRecorder: httptest.NewRecorder()}
	w.stall = func() {
		for newest() < seeded+more {
			if _, err := session.Run(ctx, "more"); err != nil {
				t.Error(err)
				return
			}
		}
		last = newest()
	}
	w.stop = func(written string) {
		if last != 0 && strings.Contains(written, fmt.Sprintf("id: %d\r\n", last)) {
			cancel()
		}
	}
	r := request(session.ID()).WithContext(ctx)
	r.Header.Set("Authorization", "Bearer token-a")
	s.ServeHTTP(w, r)
	var previous agent.EventSequence
	resets := 0
	for _, frame := range strings.Split(w.Body.String(), "\r\n\r\n") {
		if strings.Contains(frame, `"type":"stream_reset"`) {
			if strings.Contains(frame, "id: ") || !strings.Contains(frame, fmt.Sprintf(`"reason":"slow_consumer","cursor":%d}`, previous)) {
				t.Fatal(frame)
			}
			resets++
			previous = 0
			continue
		}
		for _, line := range strings.Split(frame, "\r\n") {
			if id, ok := strings.CutPrefix(line, "id: "); ok {
				value, err := strconv.ParseUint(id, 10, 64)
				if err != nil {
					t.Fatal(err)
				}
				if previous != 0 && agent.EventSequence(value) != previous+1 {
					t.Fatalf("silent hole between %d and %d", previous, value)
				}
				previous = agent.EventSequence(value)
			}
		}
	}
	if resets != 1 || previous != last {
		t.Fatal(resets, previous, last)
	}
}

func TestObserveFreshConnectionKeepsBacklogWithoutStoreRead(t *testing.T) {
	s, session, store := catchupHTTP(t)
	for i := 0; i < 50; i++ {
		if _, err := session.Run(context.Background(), fmt.Sprintf("fresh %d", i)); err != nil {
			t.Fatal(err)
		}
	}
	store.onRead = func(context.Context) error {
		t.Error("fresh stream read durable history")
		return errors.New("unexpected read")
	}
	records := session.Events()
	if len(records) != 200 {
		t.Fatal("backlog bound", len(records))
	}
	server := httptest.NewServer(s)
	defer server.Close()
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	req, _ := http.NewRequestWithContext(ctx, "GET", server.URL+"/sessions/"+string(session.ID())+"/events", nil)
	req.Header.Set("Authorization", "Bearer token-a")
	response, err := server.Client().Do(req)
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	got := catchupFrames(t, response.Body, records[len(records)-1].Sequence, false)
	want := []agent.EventSequence{}
	for _, record := range records {
		want = append(want, record.Sequence)
	}
	if !reflect.DeepEqual(got, want) || store.loads.Load() != 0 {
		t.Fatal("fresh backlog", got, want, store.loads.Load())
	}
	cancel()
	response.Body.Close()
	wait(t, func() bool { return session.Info().Subscribers == 0 })
}
