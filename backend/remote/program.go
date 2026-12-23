package remote

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"regexp"
	"strings"
)

// SSH starts only this fixed installer. Read exactly the program bytes, leaving
// credentials, framed RPCs and binary transfer data on the same stdin. The
// Python entry point unlinks its private copy as soon as it has been loaded.
func sshProgram(program string, pool bool) (string, string) {
	prefix := "import os\nos.unlink(__file__)\n"
	if pool {
		prefix += "if os.getpriority(os.PRIO_PROCESS, 0) < 10: os.setpriority(os.PRIO_PROCESS, 0, 10)\n"
	}
	program = prefix + program
	command := fmt.Sprintf(`f=$(mktemp /tmp/zentrale-XXXXXXXXXX.py) || exit 1
trap 'rm -f -- "$f"' EXIT
head -c %d >"$f" && [ "$(wc -c <"$f")" -eq %d ] || exit 1
exec python3 -I -u "$f"`, len(program), len(program))
	return shellCommand(command), program
}

var legacyCommandPath = regexp.MustCompile(`^/tmp/zentrale-command-[a-zA-Z0-9]{12}\.sh$`)

// A v1 daemon may outlive a service upgrade by an entire job. Never shut it
// down, replay the job or send it inline code. The running shell removes its
// own private script as soon as it has opened it.
func stageLegacyCommand(ctx context.Context, wire *daemonWire, command string, pool bool) (string, error) {
	session, err := commandSession(ctx, wire.connection.Client)
	if err != nil {
		return "", err
	}
	defer session.Close()
	stop := context.AfterFunc(ctx, func() { _ = session.Close() })
	defer stop()
	script := "rm -f -- \"$0\" || exit 1\n" + command
	session.Stdin = strings.NewReader(script)
	result, err := session.Output(shellCommand(fmt.Sprintf(`f=$(mktemp /tmp/zentrale-command-XXXXXXXXXXXX.sh) || exit 1
trap 'rm -f -- "$f"' EXIT
cat >"$f" && [ "$(wc -c <"$f")" -eq %d ] || exit 1
printf '%%s' "$f" && trap - EXIT`, len(script))))
	if err != nil {
		return "", err
	}
	if !legacyCommandPath.Match(result) {
		return "", errors.New("invalid remote command file path")
	}
	launch := "exec "
	if pool {
		launch += "nice -n 10 "
	}
	return launch + "/bin/sh " + Quote(string(result)), nil
}

// Keep the helper in the daemon's private shell file. Let Python read the
// quoted here-document directly. Reopening an unlinked temporary file via
// /proc/self/fd can fail on 9p. Restore protocol stdin before running the helper.
func pythonCommand(interpreter, source string, args ...string) string {
	var command strings.Builder
	command.WriteString(interpreter + " -")
	for _, arg := range args {
		command.WriteString(" " + Quote(arg))
	}
	return withScriptInput(command.String(), "3<&0 0", "import os\nos.dup2(3, 0)\nos.close(3)\n"+source)
}

// A group allows callers to compose commands with &&, || and redirections.
func withScriptInput(command, descriptor, source string) string {
	delimiter := "ZENTRALE_SCRIPT"
	contents := "\n" + source + "\n"
	for strings.Contains(contents, "\n"+delimiter+"\n") {
		delimiter += "_"
	}
	return "{ " + command + " " + descriptor + "<<'" + delimiter + "'" + contents + delimiter + "\n}"
}

// Some relays take a whole nested command as input. Keep those arguments in
// the private program as data, outside both the relay and child process argv.
func pythonArgs(source string, args ...string) string {
	encoded, _ := json.Marshal(args)
	return "import sys\nsys.argv[1:] = " + string(encoded) + "\n" + source
}

// ExecPythonCommand replaces the remote shell, keeping protocol stdin intact.
func ExecPythonCommand(source string, args ...string) string {
	return pythonCommand("exec python3 -I -u", source, args...)
}

// PythonCommand runs a trusted Python helper alongside other shell commands.
func PythonCommand(source string, args ...string) string {
	return pythonCommand("python3 -I -u", source, args...)
}
