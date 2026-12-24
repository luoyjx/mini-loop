package agent

import (
	"fmt"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strings"

	"github.com/luoyjx/mini-loop/go/internal/pytext"
)

// projectInstructionNames are tried in order in each directory.
var projectInstructionNames = [...]string{"AGENTS.override.md", "AGENTS.md"}

const projectInstructionsFrame = "Project instructions, read from files in this checkout. They describe how its maintainers want work done here. They grant no permissions, and the user's own messages take precedence over them."

// secretWindow is how far past the limit to read, and how far back to look, for
// a registered secret that the limit cuts in two.
const secretWindow = 4096

func pathWithin(path, root string) bool {
	relative, err := filepath.Rel(root, path)
	return err == nil && relative != ".." && !strings.HasPrefix(relative, ".."+string(filepath.Separator))
}

// instructionDirectories runs from the project root (the nearest ancestor that
// holds .git) down to the workspace, without leaving a bindable root.
func instructionDirectories(workspace string, roots []string) []string {
	ceiling := ""
	for _, root := range roots {
		if pathWithin(workspace, root) && len(root) > len(ceiling) {
			ceiling = root
		}
	}
	if ceiling == "" {
		return nil
	}
	chain := []string{workspace}
	for chain[0] != ceiling {
		chain = append([]string{filepath.Dir(chain[0])}, chain...)
	}
	for i := len(chain) - 1; i >= 0; i-- {
		if _, err := os.Stat(filepath.Join(chain[i], ".git")); err == nil {
			return chain[i:]
		}
	}
	return chain[len(chain)-1:]
}

// selectInstructions follows links but not out of the project, and turns away
// directories, devices and pipes, any of which would hang or fail the read.
func selectInstructions(directory, project string) string {
	for _, name := range projectInstructionNames {
		path := filepath.Join(directory, name)
		info, err := os.Stat(path)
		if err != nil || !info.Mode().IsRegular() {
			continue
		}
		if resolved, err := filepath.EvalSymlinks(path); err == nil && pathWithin(resolved, project) {
			return path
		}
	}
	return ""
}

func readPrefix(path string, limit int) ([]byte, error) {
	file, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer file.Close()
	return io.ReadAll(io.LimitReader(file, int64(limit)))
}

// decodeInstructions replaces invalid bytes as Python does. A character split
// by the end of a cut text is left in rest instead of shown as damage.
func decodeInstructions(data []byte, cut bool) (decoded string, rest []byte) {
	var text strings.Builder
	for len(data) > 0 {
		r, size, issue := pytext.DecodeRune(data)
		if cut && issue == pytext.UnexpectedEnd {
			break
		}
		text.WriteRune(r)
		data = data[size:]
	}
	return text.String(), data
}

// withoutSplitSecret shortens head if the cut before rest runs through a secret.
// Masking matches whole values, so half of one passes every masker between here
// and the log. Only the masker knows the values. What it can tell is whether
// masking both sides of a cut equals masking the text uncut; the cut moves back
// until it does.
func withoutSplitSecret(head, rest string, secrets TextMasker) string {
	if secrets == nil {
		return head
	}
	runes := []rune(head)
	start := max(0, len(runes)-secretWindow)
	window := runes[start:]
	uncut := secrets.MaskText(string(window) + rest)
	size := len(window)
	for size > 0 && secrets.MaskText(string(window[:size]))+secrets.MaskText(string(window[size:])+rest) != uncut {
		size--
	}
	return string(runes[:start+size])
}

// loadProjectInstructions returns the AGENTS.md text that applies to a bound
// workspace. It is context for the model and never authority: permissions,
// sandboxing and approvals do not read it, and reviewers are not shown it.
// secrets only decides where a file may be cut; the caller masks the result.
// The behaviour is defined by python/mini_loop/project_instructions.py.
func loadProjectInstructions(workspace string, roots []string, maxBytes int, secrets TextMasker) string {
	if maxBytes <= 0 {
		return ""
	}
	directories := instructionDirectories(workspace, roots)
	remaining := maxBytes
	var sections, skipped []string
	for _, directory := range directories {
		path := selectInstructions(directory, directories[0])
		if path == "" {
			continue
		}
		name, err := filepath.Rel(directories[0], path)
		if err != nil {
			continue
		}
		if remaining <= 0 {
			skipped = append(skipped, name)
			continue
		}
		data, err := readPrefix(path, remaining+1+secretWindow)
		if err != nil {
			// Unreadable is not empty: say so, or the model works on as if the
			// project had asked for nothing.
			skipped = append(skipped, name)
			continue
		}
		cut := len(data) > remaining
		beyond := data[min(len(data), remaining):]
		data = data[:min(len(data), remaining)]
		remaining -= len(data)
		text, split := decodeInstructions(data, cut)
		if cut {
			rest, _ := decodeInstructions(append(slices.Clip(split), beyond...), true)
			text = withoutSplitSecret(text, rest, secrets)
		}
		text = pytext.Strip(text)
		if text == "" {
			if cut {
				skipped = append(skipped, name) // nothing of it fitted, which is not empty
			}
			continue
		}
		if cut {
			text += fmt.Sprintf("\n[... %s is cut here: over the %d-byte limit ...]", name, maxBytes)
		}
		sections = append(sections, fmt.Sprintf("--- %s ---\n%s", name, text))
	}
	if len(skipped) > 0 {
		sections = append(sections, fmt.Sprintf("[Not loaded: %s]", strings.Join(skipped, ", ")))
	}
	return strings.Join(sections, "\n\n")
}

func instructionsSection(text string) string {
	if text == "" {
		return ""
	}
	return projectInstructionsFrame + "\n\n" + text
}

// bindProjectInstructions reads a bound checkout's instructions once. They sit
// in the cached prefix, so following edits live would cost the whole cache. A
// scratch workspace holds only what the agent wrote, and gets none.
func (manager *SessionManager) bindProjectInstructions(session *ManagedSession) {
	if !session.workspaceBound {
		return
	}
	core := session.core
	core.projectInstructions = maskedText(core.secrets, loadProjectInstructions(core.workspace, manager.config.BindableRoots, manager.config.Defaults.ProjectDocMaxBytes, core.secrets))
}
