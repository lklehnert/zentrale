package remote

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"os/exec"
	"strings"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

func TestSSHProgramPreservesTrailingFramesAndKeepsSourcePrivate(t *testing.T) {
	const marker = "secret-in-the-bootstrap-ä"
	command, source := sshProgram(`import sys
assert not os.path.exists(__file__)
assert os.getpriority(os.PRIO_PROCESS, 0) >= 10
sys.stdout.buffer.write(sys.stdin.buffer.read())
# `+marker+strings.Repeat("x", 140000), true)
	if strings.Contains(command, marker) || len(command) > 512 {
		t.Fatal("SSH command contains the program")
	}
	payload := []byte{0, 0, 0, 4, 0xff, 0, '\n', 'x'}
	process := exec.Command("/bin/sh", "-c", command)
	process.Stdin = bytes.NewReader(append([]byte(source), payload...))
	if out, err := process.CombinedOutput(); err != nil || !bytes.Equal(out, payload) {
		t.Fatalf("bootstrap corrupted subsequent input: %q, %v", out, err)
	}
	truncated := exec.Command("/bin/sh", "-c", command)
	truncated.Stdin = strings.NewReader("print('partial')")
	if out, err := truncated.CombinedOutput(); err == nil || len(out) != 0 {
		t.Fatal("partial bootstrap executed")
	}
}

func TestPoolProcessFilesAndPriorityAcrossHostAliases(t *testing.T) {
	for _, poolFirst := range []bool{false, true} {
		t.Run(fmt.Sprintf("pool-first=%t", poolFirst), func(t *testing.T) {
			connector, store := daemonTestConnector(t)
			machine, err := connector.Machine("daemon-host")
			if err != nil {
				t.Fatal(err)
			}
			pool := domain.Pool{ID: "pool", Name: "Shared", MaxMachines: 1, SharedHome: true, KeyID: machine.KeyID, Machines: []domain.Machine{machine}}
			if err := store.Save("pool", pool.ID, "", pool); err != nil {
				t.Fatal(err)
			}
			ctx, cancel := context.WithTimeout(t.Context(), 20*time.Second)
			defer cancel()
			normal, err := exec.Command("nice").Output()
			if err != nil {
				t.Fatal(err)
			}
			var inherited int
			if _, err = fmt.Sscan(string(normal), &inherited); err != nil {
				t.Fatal(err)
			}
			for _, pooled := range []bool{poolFirst, !poolFirst} {
				id := machine.ID
				want := inherited
				if pooled {
					id = pool.ID + "/" + id
					want = max(10, want)
				}
				connection, err := connector.Dial(ctx, id)
				if err != nil {
					t.Fatal(err)
				}
				defer connection.Close()
				wire, err := connection.daemon.connect(ctx)
				if err != nil || !wire.fileCommands {
					t.Fatalf("missing daemon file support: %v", err)
				}
				const probe = `import os, sys, json, subprocess
from pathlib import Path
# private-zentrale-program
# ZENTRALE_SCRIPT
pids = (os.getpid(), os.getppid())
argv = [Path(f'/proc/{pid}/cmdline').read_bytes().decode() for pid in pids]
print(json.dumps([os.getpriority(os.PRIO_PROCESS, 0), int(subprocess.check_output(['nice'])), sys.stdin.buffer.read().hex(), sys.argv[1], argv]))`
				const arg = "a 'quoted' $value"
				cmd := "set -e\n" + PythonCommand(probe+"\n#"+strings.Repeat("x", 140000), arg) + "\n:"
				out, err := RunPipe(ctx, connection, cmd, strings.NewReader("\x00\xff\n"))
				if err != nil {
					t.Fatal(err)
				}
				var priority, child int
				var data, argument string
				var argv []string
				values := []any{&priority, &child, &data, &argument, &argv}
				if err := json.Unmarshal([]byte(out), &values); err != nil || priority != want || child != want || data != "00ff0a" || argument != arg || len(argv) != 2 {
					t.Fatalf("probe %s: %.300s, %v", id, out, err)
				}
				for _, line := range argv {
					if strings.Contains(line, "private-zentrale-program") || strings.Contains(line, "\x00-c\x00") || len(line) > 512 {
						t.Fatalf("%s exposed program: %.140s", id, line)
					}
				}
			}
		})
	}
}

func TestLegacyDaemonStaging(t *testing.T) {
	connector, _ := daemonTestConnector(t)
	ctx, cancel := context.WithTimeout(t.Context(), 10*time.Second)
	defer cancel()
	conn, err := connector.Dial(ctx, "daemon-host")
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	wire, err := conn.daemon.connect(ctx)
	if err != nil {
		t.Fatal(err)
	}
	command, err := stageLegacyCommand(ctx, wire, `test ! -e "$0" && printf 'private-result:' && cat`, true)
	if err != nil || strings.Contains(command, "private-result") {
		t.Fatalf("legacy command: %s %v", command, err)
	}
	out, err := RunPipe(ctx, conn, command, strings.NewReader("ok"))
	if err != nil || out != "private-result:ok" {
		t.Fatalf("legacy process %q, %v", out, err)
	}
}
