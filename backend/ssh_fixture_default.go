//go:build !native_test_ssh

package main

import "github.com/lklehnert/zentrale/agent"

func configureSyntheticSSHFixtures(_ *agent.Engine, _ string) {}
