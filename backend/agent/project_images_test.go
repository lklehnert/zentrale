package agent

import (
	"bytes"
	"encoding/json"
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

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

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
