package sandbox

import (
	"context"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/luoyjx/mini-loop/go/internal/jsonvalue"
	"github.com/luoyjx/mini-loop/go/shell"
)

// Where ml-confine is looked for, in this order, unless MINILOOP_CONFINE names it.
// It is never resolved through PATH.
var confinePrograms = []string{"/usr/local/bin/ml-confine", "/usr/bin/ml-confine"}

const confineCheckTimeout = 10 * time.Second
const confineCheckBytes = 10_000

var errRootNotUTF8 = errors.New("ml-confine cannot be given a root whose path is not UTF-8")

// ConfineSandbox confines commands on Linux with the program ml-confine.
type ConfineSandbox struct {
	rooted
	program string
}

// NewConfine takes the absolute path of ml-confine and does not run it.
func NewConfine(program string, config Config) (*ConfineSandbox, error) {
	roots, err := newRooted(config)
	if err != nil {
		return nil, err
	}
	if !filepath.IsAbs(program) {
		return nil, fmt.Errorf("ml-confine must be named by an absolute path, not %s", program)
	}
	// What a command can replace, the program or a link that names it, decides
	// whether the next command is confined. Links are followed once, here.
	directory, err := resolve(filepath.Dir(program))
	if err != nil {
		return nil, err
	}
	named := filepath.Join(directory, filepath.Base(program))
	program, err = resolve(named)
	if err != nil {
		return nil, err
	}
	for _, path := range []string{named, program} {
		if roots.canWrite(path) {
			return nil, &SandboxUnavailable{Reason: path + " is inside a writable root, where the commands it confines could replace it"}
		}
	}
	for _, paths := range [][]string{roots.config.WritableRoots, roots.config.UnreadableRoots} {
		for _, path := range paths {
			if !utf8.ValidString(path) {
				return nil, errRootNotUTF8
			}
		}
	}
	return &ConfineSandbox{rooted: roots, program: program}, nil
}
func (sandbox *ConfineSandbox) ForWorkspace(path string) (shell.Sandbox, error) {
	config, bound, err := sandbox.rebind(path)
	if err != nil {
		return nil, err
	}
	if bound {
		return sandbox, nil
	}
	return NewConfine(sandbox.program, config)
}
func (sandbox *ConfineSandbox) Describe() string { return sandbox.describe("confine") }
func (sandbox *ConfineSandbox) Preview(command string) string {
	return preview(sandbox, command)
}
func (sandbox *ConfineSandbox) Argv(command string) ([]string, error) {
	policy, err := jsonvalue.ObjectValue([]jsonvalue.Field{
		{Name: "version", Value: jsonvalue.IntegerValue(1)},
		{Name: "writable_roots", Value: textArray(sandbox.config.WritableRoots)},
		{Name: "unreadable_roots", Value: textArray(sandbox.config.UnreadableRoots)},
		{Name: "allow_network", Value: jsonvalue.BoolValue(sandbox.config.AllowNetwork)},
	}).MarshalUTF8()
	if err != nil {
		return nil, err
	}
	return []string{sandbox.program, "--policy", string(policy), "--", shellBinary, "-c", command}, nil
}
func textArray(texts []string) jsonvalue.Value {
	values := make([]jsonvalue.Value, len(texts))
	for index, text := range texts {
		values[index] = jsonvalue.TextValue(text)
	}
	return jsonvalue.ArrayValue(values)
}

// findConfine returns where ml-confine is on this host, or SandboxUnavailable.
func (host hostFacts) findConfine() (string, error) {
	places := host.confinePrograms
	if host.confine != "" {
		if !filepath.IsAbs(host.confine) {
			return "", &SandboxUnavailable{Reason: "MINILOOP_CONFINE must be an absolute path, not " + host.confine}
		}
		places = []string{host.confine}
	}
	for _, place := range places {
		if info, err := os.Stat(place); err == nil && info.Mode().IsRegular() {
			return place, nil
		}
	}
	return "", &SandboxUnavailable{Reason: fmt.Sprintf("ml-confine, which confines commands on Linux, is not at %s; install it, name its absolute path in MINILOOP_CONFINE, or use a container", strings.Join(places, " or "))}
}

// workingConfine returns a sandbox whose program has just confined a command on
// this host.
func workingConfine(program string, config Config) (shell.Sandbox, error) {
	// NewConfine refuses a program that a command in these roots could have
	// replaced. Such a one must not be run at all, so the check comes second.
	sandbox, err := NewConfine(program, config)
	if err != nil {
		return nil, err
	}
	ctx, cancel := context.WithTimeout(context.Background(), confineCheckTimeout)
	defer cancel()
	if err := checkConfine(ctx, sandbox.program); err != nil {
		return nil, err
	}
	return sandbox, nil
}
func checkConfine(ctx context.Context, program string) error {
	command := exec.CommandContext(ctx, program, "--check")
	// It has no use for the credentials in this environment.
	command.Env = []string{"PATH=" + os.Getenv("PATH")}
	stderr, err := command.StderrPipe()
	if err != nil {
		return &SandboxUnavailable{Reason: fmt.Sprintf("%s cannot be started: %v", program, err)}
	}
	configureGroup(command)
	command.Cancel = func() error {
		killGroup(command.Process)
		// Even a process outside the group holding the pipe cannot block us.
		_ = stderr.Close()
		return nil
	}
	// Drain before Wait so a child retaining stderr after the leader exits
	// remains subject to the same deadline, with its group ID still reserved.
	var diagnostic []byte
	if err = command.Start(); err == nil {
		var readErr error
		diagnostic, readErr = io.ReadAll(io.LimitReader(stderr, confineCheckBytes+1))
		if readErr != nil || len(diagnostic) > confineCheckBytes {
			killGroup(command.Process)
		}
		err = command.Wait()
		if len(diagnostic) > confineCheckBytes {
			return &SandboxUnavailable{Reason: fmt.Sprintf("%s --check exceeded %d bytes of diagnostics", program, confineCheckBytes)}
		}
		if readErr != nil {
			err = readErr
		}
	}
	if err == nil {
		return nil
	}
	if ctx.Err() != nil {
		return &SandboxUnavailable{Reason: fmt.Sprintf("%s --check did not finish within %g seconds", program, confineCheckTimeout.Seconds())}
	}
	var start *fs.PathError
	if errors.As(err, &start) {
		return &SandboxUnavailable{Reason: fmt.Sprintf("%s cannot be started: %v", program, start.Err)}
	}
	said := strings.Join(strings.Fields(strings.ToValidUTF8(string(diagnostic), "\ufffd")), " ")
	said = strings.TrimPrefix(said, "ml-confine: ")
	if said == "" {
		said = err.Error()
	}
	return &SandboxUnavailable{Reason: fmt.Sprintf("%s cannot confine commands on this host: %s", program, said)}
}
