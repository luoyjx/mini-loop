package sandbox

import (
	"bytes"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"

	"github.com/luoyjx/mini-loop/go/shell"
	"github.com/luoyjx/mini-loop/go/workspace"
)

type snapshot struct {
	Kind         string   `json:"kind"`
	Confined     bool     `json:"confined"`
	Describe     string   `json:"describe"`
	Argv         []string `json:"argv"`
	Reason       *string  `json:"reason"`
	Writable     []string `json:"writable"`
	Unreadable   []string `json:"unreadable"`
	Extra        []string `json:"extra"`
	AllowNetwork bool     `json:"allow_network"`
	Preview      string   `json:"preview"`
}
type recipe struct {
	Name         string   `json:"name"`
	Writable     []string `json:"writable"`
	Unreadable   []string `json:"unreadable"`
	Extra        []string `json:"extra"`
	AllowNetwork bool     `json:"allow_network"`
	Target       string   `json:"target"`
	Before       snapshot `json:"before"`
	After        snapshot `json:"after"`
	SameInstance bool     `json:"same_instance"`
}
type contractError struct {
	Kind    string `json:"kind"`
	Message string `json:"message"`
	Name    string `json:"name"`
}
type selection struct {
	Name               string            `json:"name"`
	System             string            `json:"system"`
	BinaryExists       bool              `json:"binary_exists"`
	Programs           map[string]string `json:"programs"`
	Links              map[string]string `json:"links"`
	Variable           *string           `json:"variable"`
	ProtectCredentials bool              `json:"protect_credentials"`
	Require            bool              `json:"require"`
	Available          bool              `json:"available"`
	UnavailableReason  *string           `json:"unavailable_reason"`
	Result             *snapshot         `json:"result"`
	Error              *contractError    `json:"error"`
}
type markerRecipe struct {
	Name     string            `json:"name"`
	Files    map[string]string `json:"files"`
	Links    map[string]string `json:"links"`
	Writable []string          `json:"writable"`
}
type contracts struct {
	Command               string            `json:"command"`
	Program               string            `json:"program"`
	ConfinePrograms       []string          `json:"confine_programs"`
	Files                 map[string]string `json:"files"`
	Links                 map[string]string `json:"links"`
	Cases                 []recipe          `json:"cases"`
	Selections            []selection       `json:"selections"`
	Markers               []markerRecipe    `json:"markers"`
	CredentialRoots       []string          `json:"credential_roots"`
	FactoryDefaults       snapshot          `json:"factory_defaults"`
	Errors                []contractError   `json:"errors"`
	Null                  snapshot          `json:"null"`
	Unavailable           snapshot          `json:"unavailable"`
	NullRebindSame        bool              `json:"null_rebind_same"`
	UnavailableRebindSame bool              `json:"unavailable_rebind_same"`
}

func fixture(t *testing.T) contracts {
	t.Helper()
	data, err := os.ReadFile("../testdata/python-sandbox.json")
	if err != nil {
		t.Fatal(err)
	}
	var result contracts
	decoder := json.NewDecoder(bytes.NewReader(data))
	decoder.DisallowUnknownFields()
	if err := decoder.Decode(&result); err != nil {
		t.Fatal(err)
	}
	return result
}
func testRoot(t *testing.T) string {
	t.Helper()
	root, err := workspace.ResolvePath(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	return root
}
func replacePaths(values []string, from, to string) []string {
	if values == nil {
		return nil
	}
	result := make([]string, len(values))
	for index, value := range values {
		result[index] = strings.ReplaceAll(value, from, to)
	}
	return result
}

// place writes recorded files, and symbolic links, with the directories that they need.
func place(t *testing.T, root string, files, links map[string]string, mode os.FileMode) {
	t.Helper()
	at := func(path string) string {
		path = strings.ReplaceAll(path, "<ROOT>", root)
		if err := os.MkdirAll(filepath.Dir(path), 0700); err != nil {
			t.Fatal(err)
		}
		return path
	}
	for path, content := range files {
		if err := os.WriteFile(at(path), []byte(strings.ReplaceAll(content, "<ROOT>", root)), mode); err != nil {
			t.Fatal(err)
		}
	}
	for path, target := range links {
		if err := os.Symlink(strings.ReplaceAll(target, "<ROOT>", root), at(path)); err != nil {
			t.Fatal(err)
		}
	}
}

// build makes the backend that a recorded row names.
func build(kind, program string, config Config) (shell.Sandbox, error) {
	if kind == "ConfineSandbox" {
		return NewConfine(program, config)
	}
	return NewSeatbelt(config)
}
func observe(t *testing.T, sandbox shell.Sandbox, command, root string) snapshot {
	t.Helper()
	argv, err := sandbox.Argv(command)
	if err != nil {
		t.Fatal(err)
	}
	posture := shell.InspectSandbox(sandbox)
	shown := sandbox.(interface {
		Describe() string
		Confined() bool
	})
	result := snapshot{Kind: posture.Name, Confined: shown.Confined(), Describe: strings.ReplaceAll(shown.Describe(), root, "<ROOT>"), Argv: replacePaths(argv, root, "<ROOT>")}
	if posture.Reason != nil {
		reason := strings.ReplaceAll(*posture.Reason, root, "<ROOT>")
		result.Reason = &reason
	}
	if sandbox, ok := sandbox.(interface {
		Configuration() Config
		Preview(string) string
	}); ok {
		config := sandbox.Configuration()
		result.Writable = replacePaths(config.WritableRoots, root, "<ROOT>")
		result.Unreadable = replacePaths(config.UnreadableRoots, root, "<ROOT>")
		result.Extra = replacePaths(config.ExtraWritable, root, "<ROOT>")
		result.AllowNetwork = config.AllowNetwork
		result.Preview = strings.ReplaceAll(sandbox.Preview(command), root, "<ROOT>")
	}
	return result
}
func equalSnapshot(t *testing.T, actual, expected snapshot) {
	t.Helper()
	if !reflect.DeepEqual(actual, expected) {
		t.Fatalf("snapshot mismatch\ngot: %#v\nwant: %#v", actual, expected)
	}
}
func TestSourceConstructionAndRebinding(t *testing.T) {
	contract := fixture(t)
	root := testRoot(t)
	t.Setenv("HOME", filepath.Join(root, "home"))
	place(t, root, contract.Files, contract.Links, 0600)
	if err := os.Mkdir(filepath.Join(root, "workspace"), 0700); err != nil {
		t.Fatal(err)
	}
	program := strings.ReplaceAll(contract.Program, "<ROOT>", root)
	kinds := make(map[string]int)
	for _, row := range contract.Cases {
		kinds[row.Before.Kind]++
		t.Run(row.Before.Kind+"-"+row.Name, func(t *testing.T) {
			sandbox, err := build(row.Before.Kind, program, Config{WritableRoots: replacePaths(row.Writable, "<ROOT>", root), UnreadableRoots: replacePaths(row.Unreadable, "<ROOT>", root), ExtraWritable: replacePaths(row.Extra, "<ROOT>", root), AllowNetwork: row.AllowNetwork})
			if err != nil {
				t.Fatal(err)
			}
			equalSnapshot(t, observe(t, sandbox, contract.Command, root), row.Before)
			rebound, err := sandbox.ForWorkspace(strings.ReplaceAll(row.Target, "<ROOT>", root))
			if err != nil {
				t.Fatal(err)
			}
			if (rebound == sandbox) != row.SameInstance {
				t.Fatal("rebind identity differs")
			}
			equalSnapshot(t, observe(t, rebound, contract.Command, root), row.After)
		})
	}
	if kinds["SeatbeltSandbox"] == 0 || kinds["ConfineSandbox"] != kinds["SeatbeltSandbox"] {
		t.Fatal("recorded backends differ", kinds)
	}
	workspace := Config{WritableRoots: []string{filepath.Join(root, "workspace")}}
	for _, row := range contract.Errors {
		var err error
		switch row.Name {
		case "empty-writable":
			_, err = NewSeatbelt(Config{})
		case "relative-program":
			_, err = NewConfine("ml-confine", workspace)
		case "program-in-writable-root":
			_, err = NewConfine(filepath.Join(root, "workspace", "bin", "ml-confine"), workspace)
		default:
			t.Fatalf("unknown error row %s", row.Name)
		}
		if err == nil || strings.ReplaceAll(err.Error(), root, "<ROOT>") != row.Message {
			t.Fatalf("%s error: %v", row.Name, err)
		}
		if _, unavailable := err.(*SandboxUnavailable); unavailable != (row.Kind == "SandboxUnavailable") {
			t.Fatalf("%s error type: %T", row.Name, err)
		}
	}
}
func TestSourceSharedGitDirectories(t *testing.T) {
	contract := fixture(t)
	for _, row := range contract.Markers {
		for _, kind := range []string{"SeatbeltSandbox", "ConfineSandbox"} {
			t.Run(row.Name+"-"+kind, func(t *testing.T) {
				root := testRoot(t)
				place(t, root, row.Files, row.Links, 0600)
				sandbox, err := build(kind, filepath.Join(root, "ml-confine"), Config{WritableRoots: []string{filepath.Join(root, "workspace")}})
				if err != nil {
					t.Fatal(err)
				}
				if writable := observe(t, sandbox, "true", root).Writable; !reflect.DeepEqual(writable, row.Writable) {
					t.Fatalf("writable roots %v, want %v", writable, row.Writable)
				}
			})
		}
	}
}
func TestSourceDefaultPlatformSelections(t *testing.T) {
	contract := fixture(t)
	if !reflect.DeepEqual(confinePrograms, contract.ConfinePrograms) {
		t.Fatal("standard places of ml-confine differ", confinePrograms)
	}
	for _, row := range contract.Selections {
		t.Run(fmt.Sprintf("%s-protect-%t-require-%t", row.Name, row.ProtectCredentials, row.Require), func(t *testing.T) {
			root := testRoot(t)
			t.Setenv("HOME", filepath.Join(root, "home"))
			place(t, root, row.Programs, row.Links, 0700)
			host := hostFacts{system: row.System, binaryExists: row.BinaryExists}
			for _, place := range contract.ConfinePrograms {
				host.confinePrograms = append(host.confinePrograms, root+place)
			}
			if row.Variable != nil {
				host.confine = strings.ReplaceAll(*row.Variable, "<ROOT>", root)
			}
			reason := host.reason()
			if reason != nil {
				*reason = strings.ReplaceAll(*reason, root, "<ROOT>")
			}
			if !reflect.DeepEqual(reason, row.UnavailableReason) || (reason == nil) != row.Available {
				t.Fatalf("availability differs: %v", reason)
			}
			value, err := defaultForHost(filepath.Join(root, "workspace"), DefaultOptions{UnreadableRoots: []string{filepath.Join(root, "operator")}, AllowNetwork: true, Require: row.Require, ProtectCredentials: &row.ProtectCredentials}, host)
			if row.Error != nil {
				failure, ok := err.(*SandboxUnavailable)
				if !ok || strings.ReplaceAll(failure.Error(), root, "<ROOT>") != row.Error.Message || value != nil {
					t.Fatalf("expected unavailable: %v", err)
				}
				return
			}
			if err != nil {
				t.Fatal(err)
			}
			equalSnapshot(t, observe(t, value, contract.Command, root), *row.Result)
		})
	}
}
func TestSourceFactoryDefaultsAndInertWrappers(t *testing.T) {
	contract := fixture(t)
	root := testRoot(t)
	t.Setenv("HOME", filepath.Join(root, "home"))
	value, err := defaultForHost(filepath.Join(root, "workspace"), DefaultOptions{}, hostFacts{system: "Darwin", binaryExists: true})
	if err != nil {
		t.Fatal(err)
	}
	equalSnapshot(t, observe(t, value, contract.Command, root), contract.FactoryDefaults)
	roots, err := DefaultUnreadableRoots()
	if err != nil || !reflect.DeepEqual(replacePaths(roots, root, "<ROOT>"), contract.CredentialRoots) {
		t.Fatal("credential roots differ", err)
	}
	null := &NullSandbox{}
	unavailable := NewUnavailable("fixture unavailable")
	equalSnapshot(t, observe(t, null, contract.Command, root), contract.Null)
	equalSnapshot(t, observe(t, unavailable, contract.Command, root), contract.Unavailable)
	nullBound, _ := null.ForWorkspace(root)
	unavailableBound, _ := unavailable.ForWorkspace(root)
	if (nullBound == null) != contract.NullRebindSame || (unavailableBound == unavailable) != contract.UnavailableRebindSame {
		t.Fatal("inert wrappers changed on rebind")
	}
}
