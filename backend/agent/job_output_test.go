package agent

import (
	"strings"
	"testing"
	"unicode/utf8"

	"github.com/lklehnert/zentrale/remote"
)

func TestJobCursorReadsUTF8AcrossStorageAndPageBoundaries(t *testing.T) {
	content := strings.Repeat("€", 200000) + "last diagnostic\n"
	var buffer remote.OutputBuffer
	_, _ = buffer.Write([]byte(content))
	window := buffer.Window()
	var result strings.Builder
	var offset uint64

	for offset < window.Total {
		text, next, omitted := readJobWindow(window, offset, 997, true)
		if next <= offset || omitted != 0 || !utf8.ValidString(text) {
			t.Fatal("broken output cursor", offset, next, omitted)
		}

		result.WriteString(text)
		offset = next
	}

	if result.String() != content {
		t.Fatal("UTF-8 was lost or replayed")
	}

	partial := remote.OutputWindow{Head: []byte{0xe2, 0x82}, Total: 2}
	if text, next, _ := readJobWindow(partial, 0, 256, false); text != "" || next != 0 {
		t.Fatal("incomplete live scalar consumed", text, next)
	}
}

func TestJobCursorReportsExpiredMiddleOnceAndKeepsFinalDiagnostic(t *testing.T) {
	var buffer remote.OutputBuffer
	_, _ = buffer.Write([]byte("startup\n" + strings.Repeat("x", 2*1024*1024) + "\nfinal failure\n"))
	window := buffer.Window()
	var offset, omitted uint64
	var result strings.Builder

	for offset < window.Total {
		text, next, gap := readJobWindow(window, offset, 64000, true)
		if next <= offset {
			t.Fatal("cursor stalled")
		}

		result.WriteString(text)
		offset = next
		omitted += gap
	}

	if omitted != window.Total-uint64(len(window.Head)+len(window.Tail)) ||
		strings.Count(result.String(), "output bytes expired") != 1 ||
		!strings.HasSuffix(result.String(), "final failure\n") {
		t.Fatal("lost gap or final failure", omitted)
	}
}
