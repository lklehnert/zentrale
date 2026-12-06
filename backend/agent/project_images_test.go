package agent

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"image"
	"image/png"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/remote"
)

func TestProjectImageToolStreamsReviewedSnapshotIntoNextModelRequest(t *testing.T) {
	if _, err := exec.LookPath("python3"); err != nil {
		t.Skip("Python is required for the workspace helper")
	}

	var pngFile bytes.Buffer
	if err := png.Encode(&pngFile, image.NewRGBA(image.Rect(0, 0, 3, 2))); err != nil {
		t.Fatal(err)
	}
	payload := pngFile.Bytes()
	encoded := base64.StdEncoding.EncodeToString(payload)
	reviewed := fmt.Sprintf("%x", sha256.Sum256(payload))
	var mainCalls, reviewCalls int
	provider := providerFunction(func(_ context.Context, request providers.Request) (providers.Result, error) {
		if request.System == approverInstructions {
			reviewCalls++
			text := JSON(request.Messages)
			if !strings.Contains(text, reviewed) || strings.Contains(text, encoded) {
				t.Errorf("review must receive a digest, not image bytes: %s", text)
			}

			allowed := !strings.Contains(request.Messages[len(request.Messages)-1].Content, "deny the fixture")
			return providers.Result{Text: fmt.Sprintf(`{"allowed":%t,"reason":"fixture"}`, allowed), UsageKnown: true}, nil
		}

		mainCalls++
		messages := request.Messages
		if len(messages) != 3 || messages[0].CallID != "image" || messages[1].CallID != "sibling" ||
			messages[2].Role != "user" || !strings.Contains(messages[2].Content, "scan.png") ||
			len(messages[2].Images) != 1 || messages[2].Images[0].MimeType != "image/png" ||
			!bytes.Equal(messages[2].Images[0].Data, payload) {
			t.Errorf("expected reviewed image after sibling tool results: %+v", messages)
		}
		return providers.Result{Text: "seen", UsageKnown: true}, nil
	})
	engine, record, project := executionTestEngine(t, provider, shellPeerHandler("/bin/sh", os.Environ()))
	ctx, cancel := context.WithTimeout(withTurnImages(context.Background(), record.ID), 30*time.Second)
	defer cancel()
	if err := engine.requireConnection(ctx, record.ID); err != nil {
		t.Fatal(err)
	}

	scan := filepath.Join(project.Directory, "scan.png")
	if err := os.WriteFile(scan, payload, 0600); err != nil {
		t.Fatal(err)
	}
	outside := filepath.Join(t.TempDir(), "outside.png")
	if err := os.WriteFile(outside, payload, 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, filepath.Join(project.Directory, "linked.png")); err != nil {
		t.Fatal(err)
	}
	if err := syscall.Mkfifo(filepath.Join(project.Directory, "pipe.png"), 0600); err != nil {
		t.Fatal(err)
	}

	nativeCall := func(id, path, reason string) providers.Call {
		return providers.Call{ID: id, Name: "view_image", Arguments: map[string]any{"path": path, "justification": reason}}
	}
	calls := []providers.Call{
		nativeCall("image", "scan.png", "inspect the example"),
		{ID: "sibling", Name: "get_goal"},
	}
	if err := engine.executeCalls(ctx, record, calls); err != nil {
		t.Fatal(err)
	}
	history, err := engine.loadHistory(record.ID)
	if err != nil || len(history) != 2 || strings.Contains(JSON(history), encoded) || len(history[0].Images) != 0 {
		t.Fatalf("expected metadata only in persisted history: %+v, %v", history, err)
	}
	if err := os.Remove(scan); err != nil {
		t.Fatal(err)
	}
	if projectImagesForAgent(withTurnImages(ctx, record.ID), record.ID).total != 0 ||
		projectImagesForAgent(ctx, "another-agent") != nil {
		t.Fatal("snapshot escaped its own agent and turn")
	}
	if _, _, err := engine.completeVisible(ctx, record.ID, providers.Request{Messages: history}); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(scan, payload, 0600); err != nil {
		t.Fatal(err)
	}

	if err := engine.executeCalls(ctx, record, []providers.Call{
		nativeCall("escape", outside, "try an absolute non-project path"),
		nativeCall("link", "linked.png", "try a symlink"),
		nativeCall("fifo", "pipe.png", "try a special file"),
		{ID: "denied", Name: "harness", Arguments: map[string]any{
			"action": "view_image", "arguments": `{"path":"scan.png"}`, "justification": "deny the fixture",
		}},
	}); err != nil {
		t.Fatal(err)
	}
	history, err = engine.loadHistory(record.ID)
	if err != nil || len(history) != 6 {
		t.Fatalf("missing tool receipts: %+v, %v", history, err)
	}
	for _, message := range history[2:] {
		if !toolOutputHasFailure(message.Content) {
			t.Errorf("%s unexpectedly succeeded: %s", message.CallID, message.Content)
		}
	}
	if len(projectImagesForAgent(ctx, record.ID).attach(history)) != len(history) || mainCalls != 1 || reviewCalls != 2 {
		t.Fatalf("unexpected image delivery or reviews: main=%d reviews=%d", mainCalls, reviewCalls)
	}
}

func TestProjectImageBudgetResetsAfterSuccessfulModelRequest(t *testing.T) {
	if _, err := exec.LookPath("python3"); err != nil {
		t.Skip("Python is required for the image helper")
	}
	var pngFile bytes.Buffer
	if err := png.Encode(&pngFile, image.NewRGBA(image.Rect(0, 0, 3, 2))); err != nil {
		t.Fatal(err)
	}
	var mainCalls int
	failedRequest := errors.New("fixture provider unavailable")
	provider := providerFunction(func(_ context.Context, request providers.Request) (providers.Result, error) {
		if request.System == approverInstructions {
			return providers.Result{Text: `{"allowed":true,"reason":"fixture"}`, UsageKnown: true}, nil
		}
		mainCalls++
		filename, count := "first.png", maxProjectImagesPerRequest
		if mainCalls == 3 {
			filename, count = "next.png", 1
		}
		if len(request.Messages) != 1 {
			t.Fatalf("expected one visual observation, got %d messages", len(request.Messages))
		}
		observation := request.Messages[0]
		if !strings.Contains(observation.Content, filename) || len(observation.Images) != count {
			t.Fatalf("request %d: unexpected image batch %q with %d images", mainCalls, observation.Content, len(observation.Images))
		}
		if mainCalls == 1 {
			return providers.Result{}, failedRequest
		}
		return providers.Result{Text: "seen", UsageKnown: true}, nil
	})
	engine, record, project := executionTestEngine(t, provider, shellPeerHandler("/bin/sh", os.Environ()))
	ctx := withTurnImages(t.Context(), record.ID)
	if err := engine.requireConnection(ctx, record.ID); err != nil {
		t.Fatal(err)
	}
	for _, filename := range []string{"first.png", "next.png"} {
		if err := os.WriteFile(filepath.Join(project.Directory, filename), pngFile.Bytes(), 0600); err != nil {
			t.Fatal(err)
		}
	}
	view := func(id, filename string) providers.Call {
		return providers.Call{ID: id, Name: "view_image", Arguments: map[string]any{"path": filename, "justification": "inspect scan"}}
	}
	var calls []providers.Call
	for index := range maxProjectImagesPerRequest + 1 {
		calls = append(calls, view(fmt.Sprintf("scan-%d", index), "first.png"))
	}
	if err := engine.executeCalls(ctx, record, calls); err != nil {
		t.Fatal(err)
	}
	history, err := engine.loadHistory(record.ID)
	if err != nil || len(history) != len(calls) || !strings.Contains(history[len(calls)-1].Content, errProjectImageBudget.Error()) {
		t.Fatalf("oversized tool batch did not report the next-request limit: %v", err)
	}
	// A trimmed text window can omit tool receipts. The pending images still
	// reach the model and survive an unsuccessful inference.
	if _, _, err := engine.completeVisible(ctx, record.ID, providers.Request{}); !errors.Is(err, failedRequest) {
		t.Fatal(err)
	}
	if _, _, err := engine.completeVisible(ctx, record.ID, providers.Request{}); err != nil {
		t.Fatal(err)
	}
	if state := projectImagesForAgent(ctx, record.ID); state.total != 0 || len(state.snapshots) != 0 {
		t.Fatal("successful inference did not release its image budget")
	}
	if err := engine.executeCalls(ctx, record, []providers.Call{view("next", "next.png")}); err != nil {
		t.Fatal(err)
	}
	if _, _, err := engine.completeVisible(ctx, record.ID, providers.Request{}); err != nil {
		t.Fatal(err)
	}
}

func TestReadProjectImageRejectsOversizedTruncatedOrNonRasterData(t *testing.T) {
	for _, test := range []struct {
		name string
		size int64
		data string
	}{
		{"oversized", maxProjectImageBytes + 1, ""},
		{"truncated", 3, "xx"},
		{"text", 4, "text"},
		{"bad header", 8, "\x89PNG\r\n\x1a\n"},
	} {
		t.Run(test.name, func(t *testing.T) {
			if got, err := readProjectImage(test.size, strings.NewReader(test.data)); err == nil || len(got.Data) != 0 {
				t.Fatalf("invalid file accepted: %+v, %v", got, err)
			}
		})
	}
}

func TestViewImageReadsTheVMFilesystem(t *testing.T) {
	if _, err := exec.LookPath("python3"); err != nil {
		t.Skip("Python is required for the image helper")
	}
	var pngFile bytes.Buffer
	if err := png.Encode(&pngFile, image.NewRGBA(image.Rect(0, 0, 3, 2))); err != nil {
		t.Fatal(err)
	}

	guestHome := t.TempDir()
	guestWorkspace := filepath.Join(guestHome, "project")
	if err := os.Mkdir(guestWorkspace, 0700); err != nil {
		t.Fatal(err)
	}
	guestScratchFile := filepath.Join(t.TempDir(), "preview 'image'.png")
	guestHomeFile := filepath.Join(guestHome, "linked.png")
	if err := os.WriteFile(guestScratchFile, pngFile.Bytes(), 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(guestWorkspace, "scan.png"), pngFile.Bytes(), 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(guestScratchFile, guestHomeFile); err != nil {
		t.Fatal(err)
	}
	if err := syscall.Mkfifo(filepath.Join(guestHome, "pipe.png"), 0600); err != nil {
		t.Fatal(err)
	}
	scratchPath := "/tmp/zentrale/scan-work/preview 'image'.png"
	homePath := "/home/zentrale/linked.png"
	translateGuestPaths := strings.NewReplacer(
		remote.Quote(scratchPath), remote.Quote(guestScratchFile),
		remote.Quote(homePath), remote.Quote(guestHomeFile),
	)
	staged := make(chan string, 1)
	shell := shellPeerHandler("/bin/sh", os.Environ())
	engine, record, project := vmExecutionTestEngine(t, nil, func(command string, stdin io.Reader, stdout, stderr io.Writer) int {
		if !strings.Contains(command, "<zentrale-microvm>") {
			return shell(command, stdin, stdout, stderr)
		}
		switch command := strings.ReplaceAll(command, `'"'"'`, `'`); {
		case strings.Contains(command, " 'select'"):
			fmt.Fprintln(stdout, "microvm")
		case strings.Contains(command, " 'stage'"):
			var request struct {
				Execution struct {
					Command                     string
					Tooling, Network, GuestRoot bool
				}
			}
			if err := json.NewDecoder(stdin).Decode(&request); err != nil {
				t.Error(err)
				return 1
			}
			run := request.Execution
			if run.Tooling || run.Network || run.GuestRoot || !strings.Contains(run.Command, " '' ") {
				t.Errorf("image was not staged for the unprivileged guest filesystem: %+v", run)
				return 1
			}
			select {
			case staged <- run.Command:
			default:
				t.Error("previous VM command was not run")
				return 1
			}
			fmt.Fprintln(stdout, "/tmp/test-vm/session/requests/0123456789abcdef0123456789abcdef")
		case strings.Contains(command, " 'run'"):
			select {
			case run := <-staged:
				return shell("cd "+remote.Quote(guestWorkspace)+" && "+translateGuestPaths.Replace(run), stdin, stdout, stderr)
			default:
				t.Error("VM command was not staged")
				return 1
			}
		default:
			fmt.Fprintln(stdout, "{}")
		}
		return 0
	})
	for _, filename := range []string{
		"scan.png", remote.ManagedGuestWorkspace + "/scan.png", filepath.Join(project.Directory, "scan.png"),
		scratchPath, homePath, "../linked.png",
	} {
		t.Run(filename, func(t *testing.T) {
			var snapshot domain.AttachmentImage
			metadata, err := engine.fileOperation(t.Context(), record, "view_image", map[string]any{"path": filename}, &snapshot)
			if err != nil || metadata["sandbox"] != remote.SandboxMicroVM ||
				snapshot.MimeType != "image/png" || !bytes.Equal(snapshot.Data, pngFile.Bytes()) {
				t.Fatalf("image from %q: metadata=%v, error=%v", filename, metadata, err)
			}
		})
	}
	for _, filename := range []string{"../pipe.png", "../missing.png"} {
		var snapshot domain.AttachmentImage
		_, err := engine.fileOperation(t.Context(), record, "view_image", map[string]any{"path": filename}, &snapshot)
		if err == nil || !strings.Contains(err.Error(), "unreadable in the VM") || len(snapshot.Data) != 0 {
			t.Errorf("invalid guest image %q: %v", filename, err)
		}
	}
}
