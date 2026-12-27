//go:build !darwin && !linux

package sandbox

import (
	"os"
	"os/exec"
)

func configureGroup(*exec.Cmd)      {}
func killGroup(process *os.Process) { _ = process.Kill() }

// No backend on these systems supports opening untrusted worktree markers.
func openGitLink(string) (*os.File, error) { return nil, os.ErrInvalid }
