// Package sandbox implements opt-in Source-compatible shell confinement.
// Configuration metadata does not attest to successful OS enforcement.
package sandbox

import (
	"errors"
	"fmt"
	"io"
	"os"
	"os/user"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"unicode/utf8"

	"github.com/luoyjx/mini-loop/go/internal/pytext"
	"github.com/luoyjx/mini-loop/go/shell"
	"github.com/luoyjx/mini-loop/go/workspace"
)

const Binary = "/usr/bin/sandbox-exec"
const shellBinary = "/bin/sh"

// Config is copied at construction. Only ExtraWritable survives workspace rebind.
type Config struct {
	WritableRoots   []string
	UnreadableRoots []string
	ExtraWritable   []string
	AllowNetwork    bool
}

type SeatbeltSandbox struct{ rooted }
type NullSandbox struct{}
type UnavailableSandbox struct{ reason string }
type SandboxUnavailable struct{ Reason string }

func (err *SandboxUnavailable) Error() string { return err.Reason }

var ErrNoWritableRoots = errors.New("a sandbox with no writable root cannot run a shell; pass the session workspace")

func (sandbox *NullSandbox) ForWorkspace(string) (shell.Sandbox, error) { return sandbox, nil }
func (NullSandbox) Argv(command string) ([]string, error) {
	return []string{shellBinary, "-c", command}, nil
}
func (NullSandbox) Describe() string { return "none (host execution)" }
func (NullSandbox) Confined() bool   { return false }

func NewUnavailable(reason string) *UnavailableSandbox                         { return &UnavailableSandbox{reason: reason} }
func (sandbox *UnavailableSandbox) ForWorkspace(string) (shell.Sandbox, error) { return sandbox, nil }
func (sandbox *UnavailableSandbox) Argv(command string) ([]string, error) {
	return NullSandbox{}.Argv(command)
}
func (sandbox *UnavailableSandbox) Describe() string       { return "unavailable: " + sandbox.reason }
func (sandbox *UnavailableSandbox) Confined() bool         { return false }
func (sandbox *UnavailableSandbox) SandboxReason() *string { reason := sandbox.reason; return &reason }

func NewSeatbelt(config Config) (*SeatbeltSandbox, error) {
	roots, err := newRooted(config)
	if err != nil {
		return nil, err
	}
	return &SeatbeltSandbox{roots}, nil
}
func (sandbox *SeatbeltSandbox) ForWorkspace(path string) (shell.Sandbox, error) {
	config, bound, err := sandbox.rebind(path)
	if err != nil {
		return nil, err
	}
	if bound {
		return sandbox, nil
	}
	return NewSeatbelt(config)
}
func (sandbox *SeatbeltSandbox) Describe() string { return sandbox.describe("seatbelt") }
func (sandbox *SeatbeltSandbox) Preview(command string) string {
	return preview(sandbox, command)
}

// rooted is what the confining backends share: how roots are resolved, bound and shown.
type rooted struct{ config Config }

func newRooted(config Config) (rooted, error) {
	var err error
	config.WritableRoots, err = resolveRoots(config.WritableRoots)
	if err != nil {
		return rooted{}, err
	}
	config.UnreadableRoots, err = resolveRoots(config.UnreadableRoots)
	if err != nil {
		return rooted{}, err
	}
	config.ExtraWritable, err = resolveRoots(config.ExtraWritable)
	if err != nil {
		return rooted{}, err
	}
	for _, extra := range config.ExtraWritable {
		if !slices.Contains(config.WritableRoots, extra) {
			config.WritableRoots = append(config.WritableRoots, extra)
		}
	}
	for _, root := range slices.Clone(config.WritableRoots) {
		// A registration inside any writable root can be forged by a
		// command and cannot justify granting access to the whole repository.
		gitdir := worktreeGitDir(root)
		if gitdir != "" && !(rooted{config}).canWrite(filepath.Join(gitdir, "gitdir")) {
			config.WritableRoots = append(config.WritableRoots, filepath.Dir(filepath.Dir(gitdir)))
		}
	}
	if len(config.WritableRoots) == 0 {
		return rooted{}, ErrNoWritableRoots
	}
	return rooted{config}, nil
}

// Configuration returns detached slices; concurrent command construction is read-only.
func (roots rooted) Configuration() Config {
	config := roots.config
	config.WritableRoots = slices.Clone(config.WritableRoots)
	config.UnreadableRoots = slices.Clone(config.UnreadableRoots)
	config.ExtraWritable = slices.Clone(config.ExtraWritable)
	return config
}
func (rooted) Confined() bool { return true }

// canWrite expects an absolute path without "." and "..", like the roots.
func (roots rooted) canWrite(path string) bool {
	return slices.ContainsFunc(roots.config.WritableRoots, func(root string) bool {
		return path == root || strings.HasPrefix(path, strings.TrimSuffix(root, "/")+"/")
	})
}

// rebind returns the configuration for another workspace, or reports that these
// roots are bound to it already.
func (roots rooted) rebind(path string) (config Config, bound bool, err error) {
	target, err := resolve(path)
	if err != nil {
		return Config{}, false, err
	}
	if len(roots.config.WritableRoots) == 1 && roots.config.WritableRoots[0] == target {
		return roots.config, true, nil
	}
	config = roots.Configuration()
	config.WritableRoots = []string{target}
	return config, false, nil
}
func (roots rooted) describe(backend string) string {
	reads := strings.Join(roots.config.UnreadableRoots, ", ")
	if reads == "" {
		reads = "none"
	}
	network := "network denied"
	if roots.config.AllowNetwork {
		network = "network allowed"
	}
	return fmt.Sprintf("%s (write: %s; no-read: %s; %s)", backend, strings.Join(roots.config.WritableRoots, ", "), reads, network)
}

// preview renders the exact command line, for auditing a configuration.
func preview(sandbox shell.Sandbox, command string) string {
	argv, _ := sandbox.Argv(command)
	for index, part := range argv {
		argv[index] = quote(part)
	}
	return strings.Join(argv, " ")
}

func resolveRoots(roots []string) ([]string, error) {
	result := make([]string, 0, len(roots))
	for _, path := range roots {
		root, err := resolve(path)
		if err != nil {
			return nil, err
		}
		result = append(result, root)
	}
	return result, nil
}
func resolve(path string) (string, error) {
	if strings.HasPrefix(path, "~") {
		index := strings.IndexByte(path, '/')
		if index < 0 {
			index = len(path)
		}
		var home string
		var err error
		if index == 1 {
			home, err = homeDirectory()
		} else {
			var account *user.User
			account, err = user.Lookup(path[1:index])
			if err == nil {
				home = account.HomeDir
			}
		}
		if err != nil {
			return "", errors.New("Could not determine home directory.")
		}
		path = strings.TrimRight(home, "/") + path[index:]
		if path == "" {
			path = "/"
		}
	}
	return workspace.ResolvePath(path)
}
func homeDirectory() (string, error) {
	if home, exists := os.LookupEnv("HOME"); exists {
		return home, nil
	}
	account, err := user.Current()
	if err != nil {
		return "", err
	}
	return account.HomeDir, nil
}

// worktreeGitDir returns the registered directory of a linked worktree, or "".
//
// The .git file that names it is part of the workspace, so a confined command can
// rewrite it and claim any repository. Git also keeps the opposite link, outside
// the workspace: <repo>/.git/worktrees/<name>/gitdir holds the path of the
// worktree's .git. Only a repository that names this workspace there is shared.
func worktreeGitDir(root string) string {
	marker := filepath.Join(root, ".git")
	named, ok := strings.CutPrefix(readGitLink(marker), "gitdir: ")
	if !ok || named == "" {
		return ""
	}
	if !filepath.IsAbs(named) {
		// Leave ".." in place until symlinks have been resolved.
		named = root + string(filepath.Separator) + named
	}
	// Let the kernel enforce its link traversal limit before walking the path.
	if info, err := os.Stat(named); err != nil || !info.IsDir() {
		return ""
	}
	gitdir, err := filepath.EvalSymlinks(named)
	if err != nil || !utf8.ValidString(gitdir) || filepath.Base(filepath.Dir(gitdir)) != "worktrees" ||
		filepath.Base(filepath.Dir(filepath.Dir(gitdir))) != ".git" {
		return ""
	}
	// Never follow links in the reverse direction. A command could replace
	// an old worktree inside the workspace with a link to the workspace.
	registered := readGitLink(filepath.Join(gitdir, "gitdir"))
	if !filepath.IsAbs(registered) {
		registered = filepath.Join(gitdir, registered)
	}
	if registered != marker {
		return ""
	}
	return gitdir
}

// A malformed marker must neither grant a root nor block sandbox construction.
func readGitLink(name string) string {
	const limit = 8192
	file, err := openGitLink(name)
	if err != nil {
		return ""
	}
	defer file.Close()
	if info, err := file.Stat(); err != nil || !info.Mode().IsRegular() {
		return ""
	}
	data, err := io.ReadAll(io.LimitReader(file, limit+1))
	if err != nil || len(data) > limit || !utf8.Valid(data) {
		return ""
	}
	return strings.TrimRight(string(data), "\r\n")
}

// MarkerEncodingError is retained for callers checking older constructor errors.
// Deprecated: malformed worktree markers are ignored.
type MarkerEncodingError struct {
	Offset, End int
	Byte        byte
	Issue       pytext.UTF8Issue
}

func (err *MarkerEncodingError) Error() string {
	if err.End > err.Offset {
		return fmt.Sprintf("'utf-8' codec can't decode bytes in position %d-%d: %s", err.Offset, err.End, err.Issue)
	}
	return fmt.Sprintf("'utf-8' codec can't decode byte 0x%02x in position %d: %s", err.Byte, err.Offset, err.Issue)
}

func quote(value string) string {
	if value == "" {
		return "''"
	}
	if strings.IndexFunc(value, func(r rune) bool {
		return !(r >= 'a' && r <= 'z' || r >= 'A' && r <= 'Z' || r >= '0' && r <= '9' || strings.ContainsRune("_@%+=:,./-", r))
	}) < 0 {
		return value
	}
	return "'" + strings.ReplaceAll(value, "'", "'\"'\"'") + "'"
}

// DefaultOptions keeps credential protection enabled when the option is omitted.
type DefaultOptions struct {
	UnreadableRoots    []string
	AllowNetwork       bool
	Require            bool
	ProtectCredentials *bool
}
type hostFacts struct {
	system       string
	binaryExists bool
	// confine is the value of MINILOOP_CONFINE. If it is empty, ml-confine is
	// looked for in confinePrograms.
	confine         string
	confinePrograms []string
}

func currentHost() hostFacts {
	system := runtime.GOOS
	switch system {
	case "darwin":
		system = "Darwin"
	case "linux", "android":
		system = "Linux"
	case "windows":
		system = "Windows"
	case "freebsd":
		system = "FreeBSD"
	case "openbsd":
		system = "OpenBSD"
	case "netbsd":
		system = "NetBSD"
	case "dragonfly":
		system = "DragonFly"
	case "solaris", "illumos":
		system = "SunOS"
	case "aix":
		system = "AIX"
	}
	_, err := os.Stat(Binary)
	return hostFacts{system: system, binaryExists: err == nil, confine: os.Getenv("MINILOOP_CONFINE"), confinePrograms: confinePrograms}
}

// backend returns what turns a configuration into a sandbox on this host, or
// SandboxUnavailable.
func (host hostFacts) backend() (func(Config) (shell.Sandbox, error), error) {
	switch host.system {
	case "Darwin":
		if !host.binaryExists {
			return nil, &SandboxUnavailable{Reason: Binary + " is missing on this macOS host"}
		}
		return func(config Config) (shell.Sandbox, error) { return NewSeatbelt(config) }, nil
	case "Linux":
		program, err := host.findConfine()
		if err != nil {
			return nil, err
		}
		return func(config Config) (shell.Sandbox, error) { return workingConfine(program, config) }, nil
	}
	return nil, &SandboxUnavailable{Reason: fmt.Sprintf("there is no backend for %s: Seatbelt needs macOS and ml-confine needs Linux, so confinement needs a container", host.system)}
}
func (host hostFacts) reason() *string {
	build, err := host.backend()
	if err == nil {
		// The question does not depend on the root, so any that holds nothing will do.
		_, err = build(Config{WritableRoots: []string{os.DevNull}})
	}
	if err == nil {
		return nil
	}
	reason := err.Error()
	return &reason
}

// Available reports whether NewDefault can confine commands on this host. On Linux
// it has ml-confine try.
func Available() bool            { return UnavailableReason() == nil }
func UnavailableReason() *string { return currentHost().reason() }
func DefaultUnreadableRoots() ([]string, error) {
	home, err := homeDirectory()
	if err != nil {
		return nil, err
	}
	if home == "" {
		home = "/"
	}
	roots := make([]string, 0, 8)
	for _, relative := range []string{".ssh", ".aws", ".gnupg", ".kube", ".config/gcloud", ".netrc", ".docker/config.json", ".config/gh"} {
		roots = append(roots, filepath.Join(home, relative))
	}
	return roots, nil
}
func NewDefault(path string, options DefaultOptions) (shell.Sandbox, error) {
	return defaultForHost(path, options, currentHost())
}
func defaultForHost(path string, options DefaultOptions, host hostFacts) (shell.Sandbox, error) {
	sandbox, err := confinedForHost(path, options, host)
	if err == nil {
		return sandbox, nil
	}
	var unavailable *SandboxUnavailable
	if !options.Require && errors.As(err, &unavailable) {
		return NewUnavailable(unavailable.Reason), nil
	}
	return nil, err
}
func confinedForHost(path string, options DefaultOptions, host hostFacts) (shell.Sandbox, error) {
	build, err := host.backend()
	if err != nil {
		return nil, err
	}
	roots := slices.Clone(options.UnreadableRoots)
	if options.ProtectCredentials == nil || *options.ProtectCredentials {
		credentials, err := DefaultUnreadableRoots()
		if err != nil {
			return nil, err
		}
		roots = append(credentials, roots...)
	}
	return build(Config{WritableRoots: []string{path}, UnreadableRoots: roots, AllowNetwork: options.AllowNetwork})
}
