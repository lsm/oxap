package provider

import "errors"

type ReadChunkFunc func() ([]byte, error)

type CancelledFunc func() bool

var (
	errStreamCancelled = errors.New("request cancelled")
	errStreamRead      = errors.New("read error")
)

type streamProgress []Event

func (p *streamProgress) emit(event Event) {
	*p = append(*p, event)
}

type sseReducer[C any] interface {
	decode(string) (C, error)
	push(C, *streamProgress) error
	finish(*streamProgress) (AssistantMessage, error)
}

func pumpSSE[C any](sink *EventSink, model Model, state sseReducer[C], clock streamClock, read ReadChunkFunc, cancelled CancelledFunc, inspectTail bool) {
	sink.emit(Event{Kind: EventStart, Partial: PartialMessage{
		API: model.API, Provider: model.Provider, Model: model.ID, StopReason: StopStop, Timestamp: clock.millis(),
	}})
	message, err := readSSE(sink, state, &clock, read, cancelled, inspectTail)
	if err != nil {
		sink.emit(Event{Kind: EventError, Reason: err.Error()})
		return
	}
	sink.emit(Event{Kind: EventDone, Message: &message})
}

func readSSE[C any](sink *EventSink, state sseReducer[C], clock *streamClock, read ReadChunkFunc, cancelled CancelledFunc, inspectTail bool) (AssistantMessage, error) {
	parser := NewSSEParser()
	var out streamProgress
	for {
		if clock.keepaliveDue() {
			sink.emit(Event{Kind: EventKeepalive})
		}
		if cancelled != nil && cancelled() {
			return AssistantMessage{}, errStreamCancelled
		}
		chunk, err := read()
		if err != nil {
			return AssistantMessage{}, errStreamRead
		}
		if len(chunk) == 0 {
			break
		}
		frames, err := parser.Feed(chunk)
		if err != nil {
			return AssistantMessage{}, errors.New(SSEErrorMessage(err))
		}
		for _, frame := range frames {
			if cancelled != nil && cancelled() {
				return AssistantMessage{}, errStreamCancelled
			}
			decoded, err := state.decode(frame.Data)
			if err != nil {
				return AssistantMessage{}, err
			}
			err = state.push(decoded, &out)
			emitProgress(sink, clock, out)
			out = out[:0]
			if err != nil {
				return AssistantMessage{}, err
			}
		}
	}
	if inspectTail {
		if err := inspectSSETail(parser, state); err != nil {
			return AssistantMessage{}, err
		}
	}
	message, err := state.finish(&out)
	emitProgress(sink, clock, out)
	if err == nil {
		message.Timestamp = clock.millis()
	}
	return message, err
}

func inspectSSETail[C any](parser *SSEParser, state sseReducer[C]) error {
	frames, err := parser.Feed([]byte("\n\n"))
	if err != nil {
		return errors.New(SSEErrorMessage(err))
	}
	for _, frame := range frames {
		if _, err := state.decode(frame.Data); err != nil {
			return err
		}
	}
	return nil
}

func emitProgress(sink *EventSink, clock *streamClock, events streamProgress) {
	for _, event := range events {
		event.Partial.Timestamp = clock.millis()
		sink.emit(event)
	}
}
