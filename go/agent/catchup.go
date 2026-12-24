package agent

import (
	"context"
	"errors"
	"fmt"
)

const MaxEventCatchup = 2000

var ErrEventCatchup = errors.New("event catch-up failed")

// StreamResetReason says why a resumed stream has a hole the client must know of.
type StreamResetReason string

const (
	// ResetCursorExpired: events after the cursor fall outside the window, or
	// were never stored and have left the backlog.
	ResetCursorExpired StreamResetReason = "cursor_expired"
	// ResetCursorAhead: the client has seen numbers nobody has issued, here or in
	// the store another process may be writing. A crash after streamed fragments
	// produces it. Start over from the backlog.
	ResetCursorAhead StreamResetReason = "cursor_ahead"
	// ResetSlowConsumer: the subscriber's own queue shed its oldest events.
	ResetSlowConsumer StreamResetReason = "slow_consumer"
)

// EventCatchup is what a resuming subscriber missed. An empty Reset means that
// Records and the subscription together leave nothing out.
type EventCatchup struct {
	Records []SessionEventRecord
	Reset   StreamResetReason
}

// CatchUpEvents returns only the records of ResumeEvents, for readers that do
// not present the stream to a client.
func (session *ManagedSession) CatchUpEvents(ctx context.Context, cursor EventSequence) ([]SessionEventRecord, error) {
	resumed, err := session.ResumeEvents(ctx, cursor)
	return resumed.Records, err
}

// ResumeEvents reads a bounded historical window from the configured backend.
// Callers must subscribe before reading, then de-duplicate queued events against
// the greatest delivered sequence. A zero cursor keeps the fresh backlog path.
// This read does not claim a lease, install authority, or enable a backend.
func (session *ManagedSession) ResumeEvents(ctx context.Context, cursor EventSequence) (EventCatchup, error) {
	if err := ctx.Err(); err != nil {
		return EventCatchup{}, err
	}
	if cursor == 0 {
		return EventCatchup{}, nil
	}
	rows, err := session.storedWindow(ctx)
	if err != nil {
		return EventCatchup{}, err
	}
	newest := EventSequence(0)
	for _, row := range rows {
		newest = max(newest, row.Sequence)
	}
	// Read after the store, so that a write that failed meanwhile is seen.
	issued, lost, unstored := session.core.events.unstoredAfter(cursor)
	if cursor > max(issued, newest) {
		return EventCatchup{Reset: ResetCursorAhead}, nil
	}
	resumed := EventCatchup{Records: make([]SessionEventRecord, 0, len(rows))}
	if lost > cursor {
		resumed.Reset = ResetCursorExpired
	}
	var previous EventSequence
	for i, row := range rows {
		if row.SessionID != session.ID() || row.Sequence == 0 || row.Event.Ephemeral() {
			return EventCatchup{}, fmt.Errorf("%w: invalid stored scope", ErrEventCatchup)
		}
		if row.Sequence <= previous {
			// A process whose lease had lapsed stored it, or the rows before it,
			// under numbers that were given out twice. One such row must not end
			// every later resume, nor move the client's cursor back.
			if row.Sequence > cursor {
				resumed.Reset = ResetCursorExpired
			}
			continue
		}
		// Re-decode the closed archival projection. Even an embedding backend
		// cannot introduce live capabilities or aliased mutable payloads here.
		encoded, err := row.MarshalArchiveJSON()
		if row.Event.workflow.observation != nil {
			encoded, err = row.MarshalWorkflowArchiveJSON(nil)
		}
		if err != nil {
			return EventCatchup{}, fmt.Errorf("%w: %w", ErrEventCatchup, err)
		}
		decoded, err := DecodeStoredEvent(encoded)
		if err != nil {
			return EventCatchup{}, fmt.Errorf("%w: %w", ErrEventCatchup, err)
		}
		previous = decoded.Sequence
		switch {
		case decoded.Sequence <= cursor:
		case i == 0 && len(rows) > MaxEventCatchup:
			resumed.Reset = ResetCursorExpired
		default:
			// An event whose write failed exists only in the backlog. The queue
			// holds it too, but this newer row would carry the client past it.
			for len(unstored) > 0 && unstored[0].Sequence < decoded.Sequence {
				resumed.Records = append(resumed.Records, unstored[0])
				unstored = unstored[1:]
			}
			resumed.Records = append(resumed.Records, decoded)
		}
	}
	return resumed, nil
}

// storedWindow reads the newest stored rows, one more than the window: if even
// that row is newer than a cursor, its client missed it and will not receive it.
func (session *ManagedSession) storedWindow(ctx context.Context) ([]SessionEventRecord, error) {
	p := session.core.persistence
	if p == nil {
		return nil, nil
	}
	p.mu.Lock()
	store, disabled := p.store, p.disabled
	p.mu.Unlock()
	if disabled {
		return nil, nil
	}
	// Never hold the persistence lock across backend reads: live capture must
	// remain able to persist and publish while a subscriber is catching up.
	var head EventOrdinal
	var rows []SessionEventRecord
	err := stateFault(func() error {
		var err error
		head, err = store.EventCursor(ctx, session.ID())
		if err != nil || head == 0 {
			return err
		}
		after := EventOrdinal(0)
		if head > MaxEventCatchup+1 {
			after = head - MaxEventCatchup - 1
		}
		limit := MaxEventCatchup + 1
		rows, err = store.LoadEvents(ctx, session.ID(), after, &limit)
		return err
	})
	if err != nil {
		return nil, fmt.Errorf("%w: %w", ErrEventCatchup, err)
	}
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	if len(rows) > MaxEventCatchup+1 {
		return nil, fmt.Errorf("%w: backend exceeded window", ErrEventCatchup)
	}
	return rows, nil
}
