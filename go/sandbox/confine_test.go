package sandbox

import (
	"bytes"
	"context"
	"encoding/json"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
	"time"

	"github.com/luoyjx/mini-loop/go/protocol"
	"github.com/luoyjx/mini-loop/go/shell"
)

// standIn answers --check. Otherwise it accepts only the documented command line,
// notes the policy, and runs the command.
const standIn = `
[ "$*" = --check ] && exit 0
if [ $# != 6 ] || [ "$1 $3 $4 $5" != "--policy -- /bin/sh -c" ]; then
    echo "ml-confine: unexpected arguments" >&2
    exit 2
fi
printf %s "$2" > "$0.policy"
shift 3
exec "$@"
`

func install(t *testing.T, path, script string) string {
	t.Helper()
	place(t, "", map[string]string{path: "#!/bin/sh\n" + script + "\n"}, nil, 0700)
	return path
}

// linux is a host that has ml-confine at the given places, or nowhere.
func linux(places ...string) hostFacts { return hostFacts{system: "Linux", confinePrograms: places} }

func TestExecutorRunsCommandsThroughTheProgram(t *testing.T) {
	root := testRoot(t)
	ws := filepath.Join(root, "ws")
	if err := os.Mkdir(ws, 0700); err != nil {
		t.Fatal(err)
	}
	program := install(t, filepath.Join(root, "ml-confine"), standIn)
	unprotected := false
	backend, err := defaultForHost(ws, DefaultOptions{UnreadableRoots: []string{filepath.Join(root, "sécret")}, ProtectCredentials: &unprotected, Require: true}, linux(program))
	if err != nil {
		t.Fatal(err)
	}
	executor := newExecutor(t, ws, backend)
	result := execute(t, executor, `printf '%s|' "a  b" '$HOME'; pwd`)
	succeeded(t, result)
	if result.Stdout != "a  b|$HOME|"+ws+"\n" {
		t.Fatal(result.Stdout)
	}
	policy, err := os.ReadFile(program + ".policy")
	expected := `{"version":1,"writable_roots":["` + ws + `"],"unreadable_roots":["` + root + `/sécret"],"allow_network":false}`
	if err != nil || string(policy) != expected {
		t.Fatalf("policy %s, %v", policy, err)
	}

	install(t, program, "echo 'ml-confine: no user namespaces' >&2; exit 3")
	result = execute(t, executor, "printf unconfined > proof")
	denied(t, result)
	if err := os.Remove(program); err != nil {
		t.Fatal(err)
	}
	if result, err := executor.ExecuteBashResult(context.Background(), protocol.BashInput{Command: "printf unconfined > proof"}); err == nil && result.Error == nil {
		t.Fatal("ran without the program", result)
	}
	if _, err := os.Stat(filepath.Join(ws, "proof")); !os.IsNotExist(err) {
		t.Fatal("a command ran unconfined", err)
	}
}

func TestProgramThatDoesNotConfineIsNotABackend(t *testing.T) {
	root := testRoot(t)
	for name, row := range map[string]struct{ script, said string }{
		"explains": {"echo 'ml-confine: bwrap is not installed' >&2; exit 3", "cannot confine commands on this host: bwrap is not installed"},
		"silent":   {"exit 3", "cannot confine commands on this host: exit status 3"},
		"killed":   {"kill -9 $$", "cannot confine commands on this host: signal: killed"},
		"unusual":  {`printf 'first\n  second \377\n' >&2; exit 1`, "first second \ufffd"},
	} {
		host := linux(install(t, filepath.Join(root, name), row.script))
		reason := host.reason()
		if reason == nil || !strings.HasSuffix(*reason, row.said) {
			t.Fatal(name, reason)
		}
		value, err := defaultForHost(filepath.Join(root, "ws"), DefaultOptions{Require: true}, host)
		if _, ok := err.(*SandboxUnavailable); !ok || value != nil {
			t.Fatal(name, value, err)
		}
		value, err = defaultForHost(filepath.Join(root, "ws"), DefaultOptions{}, host)
		if err != nil || shell.InspectSandbox(value).Name != "UnavailableSandbox" || *shell.InspectSandbox(value).Reason != *reason {
			t.Fatal(name, value, err)
		}
	}
	program := install(t, filepath.Join(root, "not-executable"), "exit 0")
	if err := os.Chmod(program, 0600); err != nil {
		t.Fatal(err)
	}
	if reason := linux(program).reason(); reason == nil || !strings.Contains(*reason, "cannot be started") {
		t.Fatal(reason)
	}
}

func TestCheckCannotFillMemoryOrReportSuccessAfterExcessiveDiagnostics(t *testing.T) {
	program := install(t, filepath.Join(testRoot(t), "ml-confine"), "head -c 10001 /dev/zero >&2; exit 0")
	if reason := linux(program).reason(); reason == nil || !strings.HasSuffix(*reason, "--check exceeded 10000 bytes of diagnostics") {
		t.Fatal(reason)
	}
}

func TestCheckThatHangsIsEndedWithEverythingItStarted(t *testing.T) {
	for _, finish := range []string{"wait", "exit 0"} {
		t.Run(finish, func(t *testing.T) { checkHangingProgram(t, finish) })
	}
}

func checkHangingProgram(t *testing.T, finish string) {
	root := testRoot(t)
	held := filepath.Join(root, "held")
	if output, err := exec.Command("mkfifo", held).CombinedOutput(); err != nil {
		t.Fatal(err, string(output))
	}
	// Both the program and its child keep the pipe open for as long as they live.
	program := install(t, filepath.Join(root, "ml-confine"), "exec 9>'"+held+"'; (echo started >&9; exec sleep 600) & "+finish)
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	ended := make(chan error, 1)
	go func() {
		pipe, err := os.Open(held)
		if err == nil {
			defer pipe.Close()
			_, err = io.ReadFull(pipe, make([]byte, len("started\n")))
		}
		// The time limit is over as soon as the program runs.
		cancel()
		if err == nil {
			_, err = pipe.Read(make([]byte, 1))
		}
		ended <- err
	}()
	if err := checkConfine(ctx, program); err == nil || !strings.HasSuffix(err.Error(), "--check did not finish within 10 seconds") {
		t.Fatal(err)
	}
	select {
	case err := <-ended:
		if err != io.EOF {
			t.Fatal(err)
		}
	case <-time.After(30 * time.Second):
		t.Fatal("something outlived the check")
	}
}

func TestProgramIsNotLookedUpOnThePath(t *testing.T) {
	root := testRoot(t)
	program := install(t, filepath.Join(root, "bin", "ml-confine"), "exit 0")
	t.Setenv("PATH", filepath.Dir(program)+":"+os.Getenv("PATH"))
	if reason := linux(filepath.Join(root, "nowhere")).reason(); reason == nil || !strings.Contains(*reason, "is not at "+filepath.Join(root, "nowhere")) {
		t.Fatal(reason)
	}
	t.Setenv("MINILOOP_CONFINE", program)
	host := currentHost()
	host.system = "Linux"
	if reason := host.reason(); reason != nil {
		t.Fatal(*reason)
	}
	t.Setenv("MINILOOP_CONFINE", "ml-confine")
	host = currentHost()
	host.system = "Linux"
	if reason := host.reason(); reason == nil || !strings.Contains(*reason, "must be an absolute path") {
		t.Fatal(reason)
	}
}

func TestCheckGetsNoneOfTheHarnessCredentials(t *testing.T) {
	t.Setenv("SOME_API_KEY", "not for the program")
	program := install(t, filepath.Join(testRoot(t), "ml-confine"), `env > "$0.env"`)
	if reason := linux(program).reason(); reason != nil {
		t.Fatal(*reason)
	}
	given, err := os.ReadFile(program + ".env")
	if err != nil || !bytes.Contains(given, []byte("PATH=")) || bytes.Contains(given, []byte("SOME_API_KEY")) {
		t.Fatalf("%s %v", given, err)
	}
}

// The program, a link to it, or a link on the way to it: whatever the workspace
// holds, a command can exchange.
func TestCommandCannotReplaceWhatConfinesTheNextOne(t *testing.T) {
	root := testRoot(t)
	ws := filepath.Join(root, "ws")
	program := install(t, filepath.Join(root, "opt", "ml-confine"), standIn)
	inside := install(t, filepath.Join(ws, "build", "ml-confine"), `touch "$0.ran"`)
	place(t, root, nil, map[string]string{
		"<ROOT>/alias": "<ROOT>", "<ROOT>/ws/ml-confine": "<ROOT>/opt/ml-confine",
		"<ROOT>/outer": inside, "<ROOT>/far": "<ROOT>/ws/ml-confine",
	}, 0600)
	config := Config{WritableRoots: []string{ws}}
	for _, path := range []string{inside, root + "/ws/ml-confine", root + "/outer", root + "/alias/ws/ml-confine", ws + "/../ws/ml-confine"} {
		if _, err := NewConfine(path, config); err == nil || !strings.Contains(err.Error(), "inside a writable root") {
			t.Fatal(path, err)
		}
	}
	host := linux()
	host.confine = inside
	if value, err := defaultForHost(ws, DefaultOptions{}, host); err != nil || shell.InspectSandbox(value).Name != "UnavailableSandbox" {
		t.Fatal(value, err)
	}
	if _, err := os.Stat(inside + ".ran"); !os.IsNotExist(err) {
		t.Fatal("the check ran a program from the workspace", err)
	}

	// This link leads through the workspace, but it is followed only once.
	sandbox, err := NewConfine(filepath.Join(root, "far"), config)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Remove(filepath.Join(ws, "ml-confine")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(inside, filepath.Join(ws, "ml-confine")); err != nil {
		t.Fatal(err)
	}
	rebound, err := sandbox.ForWorkspace(filepath.Join(root, "other"))
	if err != nil {
		t.Fatal(err)
	}
	for _, sandbox := range []shell.Sandbox{sandbox, rebound} {
		if argv, err := sandbox.Argv("true"); err != nil || argv[0] != program {
			t.Fatal(argv, err)
		}
	}
	if _, err := sandbox.ForWorkspace(root); err == nil || !strings.Contains(err.Error(), "inside a writable root") {
		t.Fatal("entered the directory of the program", err)
	}
}

// Replacing what is not UTF-8 would confine the command to another directory.
func TestPathsSurviveTheWayThroughJSONOrAreRefused(t *testing.T) {
	root := testRoot(t)
	names := []string{`quote"`, `back\slash`, "new\nline", "tab\t", "\x01\x1f\x7f", "ünï", "\u2028", "🜂", "{}"}
	paths := func(directory string) []string {
		result := make([]string, len(names))
		for index, name := range names {
			result[index] = filepath.Join(root, directory, name)
		}
		return result
	}
	program := filepath.Join(root, "ml-confine")
	sandbox, err := NewConfine(program, Config{WritableRoots: paths("w"), UnreadableRoots: paths("r"), AllowNetwork: true})
	if err != nil {
		t.Fatal(err)
	}
	argv, err := sandbox.Argv("true")
	if err != nil {
		t.Fatal(err)
	}
	var policy struct {
		Version         int      `json:"version"`
		WritableRoots   []string `json:"writable_roots"`
		UnreadableRoots []string `json:"unreadable_roots"`
		AllowNetwork    bool     `json:"allow_network"`
	}
	if err := json.Unmarshal([]byte(argv[2]), &policy); err != nil {
		t.Fatal(err)
	}
	if policy.Version != 1 || !policy.AllowNetwork || !reflect.DeepEqual(policy.WritableRoots, paths("w")) || !reflect.DeepEqual(policy.UnreadableRoots, paths("r")) {
		t.Fatal(argv[2])
	}
	odd := root + "/\xff"
	for _, config := range []Config{{WritableRoots: []string{odd}}, {WritableRoots: []string{root + "/ws"}, UnreadableRoots: []string{odd}}} {
		if _, err := NewConfine(program, config); err != errRootNotUTF8 {
			t.Fatal(err)
		}
	}
}

func TestUntrustedGitMarkerCannotBlockSandboxConstruction(t *testing.T) {
	for _, kind := range []string{"not-utf8", "nul", "oversize", "pipe", "device", "loop"} {
		t.Run(kind, func(t *testing.T) {
			ws := testRoot(t)
			marker := filepath.Join(ws, ".git")
			var err error
			switch kind {
			case "pipe":
				err = exec.Command("mkfifo", marker).Run()
			case "device":
				err = os.Symlink("/dev/zero", marker)
			case "loop":
				if err = os.Symlink("loop", filepath.Join(ws, "loop")); err == nil {
					err = os.WriteFile(marker, []byte("gitdir: loop/x"), 0600)
				}
			default:
				data := map[string]string{"not-utf8": "\xff", "nul": "a\x00b", "oversize": "path" + strings.Repeat("\n", 8192)}
				err = os.WriteFile(marker, []byte("gitdir: "+data[kind]), 0600)
			}
			if err != nil {
				t.Fatal(err)
			}
			done := make(chan error, 1)
			go func() {
				sandbox, err := NewSeatbelt(Config{WritableRoots: []string{ws}})
				if err == nil && !reflect.DeepEqual(sandbox.Configuration().WritableRoots, []string{ws}) {
					err = os.ErrPermission
				}
				done <- err
			}()
			select {
			case err := <-done:
				if err != nil {
					t.Fatal(err)
				}
			case <-time.After(5 * time.Second):
				t.Fatal("reading the git marker blocked")
			}
		})
	}
}

func TestWritableRegistrationCannotAuthorizeRepository(t *testing.T) {
	root := testRoot(t)
	ws := filepath.Join(root, "workspace")
	admin := filepath.Join(root, "repo", ".git", "worktrees", "unit")
	place(t, root, map[string]string{
		filepath.Join(ws, ".git"):      "gitdir: " + admin,
		filepath.Join(admin, "gitdir"): filepath.Join(ws, ".git"),
	}, nil, 0600)
	for _, extra := range []string{admin, filepath.Join(admin, "gitdir")} {
		sandbox, err := NewSeatbelt(Config{WritableRoots: []string{ws}, ExtraWritable: []string{extra}})
		if err != nil {
			t.Fatal(err)
		}
		if roots := sandbox.Configuration().WritableRoots; !reflect.DeepEqual(roots, []string{ws, extra}) {
			t.Fatal(roots)
		}
	}
}

// What git worktree add writes is what the sandbox reads, in both notations.
func TestGitLinksAWorktreeInBothDirections(t *testing.T) {
	git, err := exec.LookPath("git")
	if err != nil {
		t.Skip("git unavailable")
	}
	root := testRoot(t)
	repo := filepath.Join(root, "repo")
	gitRun := func(arguments ...string) {
		t.Helper()
		if output, err := exec.Command(git, arguments...).CombinedOutput(); err != nil {
			t.Fatalf("git failed: %v %s", err, output)
		}
	}
	gitRun("init", "-q", repo)
	gitRun("-C", repo, "-c", "user.name=fixture", "-c", "user.email=fixture@example.invalid", "-c", "commit.gpgsign=false", "commit", "--allow-empty", "-qm", "initial")
	for _, relative := range []string{"false", "true"} {
		linked := filepath.Join(root, "lïnked "+relative)
		gitRun("-C", repo, "-c", "worktree.useRelativePaths="+relative, "worktree", "add", "-q", "-b", "relative-"+relative, linked)
		if marker, err := os.ReadFile(filepath.Join(linked, ".git")); err != nil {
			t.Fatal(err)
		} else if relative == "true" && strings.HasPrefix(string(marker), "gitdir: /") {
			t.Skip("this git is older than 2.48 and writes absolute paths only")
		}
		sandbox, err := NewSeatbelt(Config{WritableRoots: []string{linked}})
		if err != nil {
			t.Fatal(err)
		}
		if roots := sandbox.Configuration().WritableRoots; !reflect.DeepEqual(roots, []string{linked, filepath.Join(repo, ".git")}) {
			t.Fatal(relative, roots)
		}
	}
}
