package agent

import (
	"context"
	"crypto/sha256"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func TestDefaultFileReadIsBoundedForNamedToolsAndDispatcher(t *testing.T) {
	engine, record, project := executionTestEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) {
		return providers.Result{Text: `{"allowed":true,"reason":"","blanket":false}`, UsageKnown: true}, nil
	}), shellPeerHandler("/bin/sh", os.Environ()))
	if err := os.MkdirAll(project.Directory, 0o700); err != nil {
		t.Fatal(err)
	}

	content := strings.Repeat("visible line\n", 200) + "suffix outside the default preview\n"
	if err := os.WriteFile(filepath.Join(project.Directory, "large.txt"), []byte(content), 0o600); err != nil {
		t.Fatal(err)
	}

	raw, err := engine.file(context.Background(), record, "read_file", map[string]any{
		"path": "large.txt",
	})
	if err != nil || raw["sha256"] != fmt.Sprintf("%x", sha256.Sum256([]byte(content))) {
		t.Fatal("default preview no longer hashes the entire file", err)
	}

	for _, call := range []providers.Call{
		{Name: "read_file", Arguments: map[string]any{"path": "large.txt"}},
		{
			Name: "harness",
			Arguments: map[string]any{
				"action":    "read_file",
				"arguments": `{"path":"large.txt"}`,
			},
		},
	} {
		result, err := engine.dispatch(context.Background(), record, call)
		encoded := JSON(result)
		if err != nil ||
			strings.Contains(encoded, "suffix outside") ||
			!strings.Contains(encoded, `"hasMore":true`) ||
			!strings.Contains(encoded, `"totalLines":201`) {
			t.Fatalf("%s: default read was not bounded: %v", call.Name, err)
		}
	}
}

func TestNativeToolsStillDenyProjectMutationAndKeepPlanPrivate(t *testing.T) {
	engine, record, project := executionTestEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) {
		return providers.Result{
			Text:       `{"allowed":false,"reason":"Not authorized","blanket":false}`,
			UsageKnown: true,
		}, nil
	}), shellPeerHandler("/bin/sh", os.Environ()))

	_, err := engine.dispatch(
		context.Background(),
		record,
		providers.Call{
			Name: "apply_patch",
			Arguments: map[string]any{
				"input": "*** Begin Patch\n*** Add File: denied.txt\n+must not exist\n*** End Patch",
			},
		},
	)
	if err == nil {
		t.Fatal("denied native patch executed")
	}

	if _, err := os.Stat(filepath.Join(project.Directory, "denied.txt")); !os.IsNotExist(err) {
		t.Fatal("denied patch touched a file")
	}

	valid := map[string]any{"plan": []any{map[string]any{"step": "Own plan", "status": "in_progress"}}}
	if _, err := engine.dispatch(context.Background(), record, providers.Call{
		Name:      "update_plan",
		Arguments: valid,
	}); err != nil {
		t.Fatal("own plan unexpectedly required approval", err)
	}

	if _, err := engine.updatePlan(
		record,
		map[string]any{
			"plan": []any{
				map[string]any{
					"step":   "One",
					"status": "in_progress",
				},
				map[string]any{
					"step":   "Two",
					"status": "in_progress",
				},
			},
		},
	); err == nil {
		t.Fatal("ambiguous active plan was accepted")
	}

	var saved taskPlan
	if err := engine.Store.Load("plan", record.ID, &saved); err != nil || saved.Plan[0].Step != "Own plan" {
		t.Fatal("invalid plan overwrote the saved one", saved, err)
	}

	if _, err := engine.executeInspection(
		context.Background(),
		record,
		domain.Agent{
			ID: record.ApproverID,
		},
		providers.Call{
			Name:      "update_plan",
			Arguments: valid,
		},
	); err == nil {
		t.Fatal("approver gained a mutating native tool")
	}
}

func TestForegroundYieldKeepsJobAlive(t *testing.T) {
	running := &runningJob{
		done: make(chan struct{}),
		job: domain.Job{
			ID:     "job",
			Status: "running",
		},
		cancel: func() { t.Error("yield cancelled the job") },
	}

	result, err := waitForForegroundFor(context.Background(), running, "microvm", time.Millisecond)
	if err != nil || result.(map[string]any)["jobId"] != "job" {
		t.Fatal(result, err)
	}

	running.job.Status = "completed"
	close(running.done)
	result, err = waitForForegroundFor(context.Background(), running, "microvm", time.Millisecond)
	if err != nil || result.(map[string]any)["job"].(domain.Job).Status != "completed" {
		t.Fatal(result, err)
	}
}
