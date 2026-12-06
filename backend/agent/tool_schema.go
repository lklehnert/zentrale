package agent

import (
	"encoding/json"

	"github.com/lklehnert/zentrale/providers"
)

func objectSchema(properties map[string]any, required ...string) map[string]any {
	if required == nil {
		required = []string{}
	}

	return map[string]any{
		"type":       "object",
		"properties": properties,
		"required":   required,
	}
}

func harnessTool() providers.Tool {
	return providers.Tool{
		Name:        "harness",
		Description: "Use Zentrale's tools. Environmental actions require approval. Request network=true for each interaction that needs internet access.",
		Schema: objectSchema(map[string]any{
			"action": map[string]any{"type": "string"},
			"arguments": map[string]any{
				"type":        "string",
				"description": "Action-specific JSON object encoded as a string",
			},
			"justification": map[string]any{"type": "string"},
			"network":       map[string]any{"type": "boolean"},
		}, "action", "arguments"),
	}
}

func workspaceInspectionTool() providers.Tool {
	return providers.Tool{
		Name: workspaceInspectionAction,
		Description: "First choice for reading project files, searching text and finding files. Send all independent inspections needed for the next decision in one batch. " +
			"The sandboxed, read-only helper runs independent items concurrently, preserves input order and returns bounded results. " +
			"Use an instructions item to include applicable AGENTS.md guides for a project subdirectory. " +
			"Use a narrower path, pattern or range when output is truncated. Use read_file for individually reviewed reads outside the workspace or on a machine without a sandbox.",
		Schema: objectSchema(map[string]any{
			"items": map[string]any{
				"type": "array", "minItems": 1, "maxItems": maxWorkspaceInspections,
				"items": objectSchema(map[string]any{
					"action":  map[string]any{"type": "string", "enum": []string{"read", "search", "files", "instructions"}},
					"path":    textProperty("Project-relative file for read, or optional directory for search, files and instructions."),
					"offset":  integerProperty(1, 10000000),
					"limit":   integerProperty(1, 200),
					"pattern": textProperty("Regular expression, required for search."),
					"glob":    textProperty("Optional file glob for search or files."),
				}, "action"),
			},
		}, "items"),
	}
}

func textProperty(description string) map[string]any {
	return map[string]any{"type": "string", "description": description}
}

func integerProperty(minimum, maximum int) map[string]any {
	return map[string]any{"type": "integer", "minimum": minimum, "maximum": maximum}
}

func executionTool() providers.Tool {
	return providers.Tool{
		Name: "exec_command",
		Description: "Run a POSIX shell command in the remote sandbox. Defaults to the project root. " +
			"Choose an explicit finite timeout_ms appropriate for this command, including background and interactive jobs. " +
			"Network access is reviewed independently for each call. " +
			"Use inspect_workspace when you only need project file ranges, searches or file listings. Long commands return a jobId. Set interactive=true to keep stdin open, or tty=true for a real terminal. " +
			"Use write_stdin for input. job_poll returns status and optional output with nextCursor.",
		Schema: objectSchema(map[string]any{
			"cmd":       textProperty("Shell command. Batch independent inspections when their inputs are already known."),
			"workdir":   textProperty("Optional working directory relative to the project root. Defaults to the root for each command."),
			"machineId": textProperty("Optional exact assigned machine for this job; does not change the agent's default machine."),
			"gpu": map[string]any{
				"type":        "boolean",
				"description": "Reserve a configured GPU host for this job. Without machineId, choose a free GPU host within pool limits; never use CPU fallback.",
			},
			"background": map[string]any{
				"type":        "boolean",
				"description": "Return immediately with a jobId so independent jobs can overlap, including on different GPU hosts.",
			},
			"yield_time_ms":    integerProperty(1000, 30000),
			"timeout_ms":       integerProperty(1, 604800000),
			"interactive":      map[string]any{"type": "boolean"},
			"tty":              map[string]any{"type": "boolean"},
			"max_output_bytes": integerProperty(256, 64000),
			"network":          map[string]any{"type": "boolean"},
			"justification":    textProperty("Why network access is needed, when applicable."),
		}, "cmd", "timeout_ms"),
	}
}

func fileReadTool() providers.Tool {
	return providers.Tool{
		Name: "read_file",
		Description: "Read an exact, reviewed file excerpt. offset is a 1-based line number; " +
			"limit defaults to 200 lines. hasMore and totalLines identify additional content. " +
			"Request only relevant ranges.",
		Schema: objectSchema(map[string]any{
			"path":          textProperty("Project-relative or absolute project file path."),
			"machineId":     textProperty("Optional exact assigned job machine to inspect; does not change the default connection."),
			"offset":        integerProperty(1, 10000000),
			"limit":         integerProperty(1, 2000),
			"justification": textProperty("Reason for this read, if needed."),
		}, "path"),
	}
}

func inspectTool() providers.Tool {
	return providers.Tool{
		Name: "inspect",
		Description: `Read-only inspection: read_file {path,machineId?,offset?:1-based line,limit?:lines}, inspect_workspace {machineId?,items:[{action:read|files|search,path?,offset?,limit?,pattern?,glob?}]}, history {agentId?,search?,before?,limit?:1..50} returns bounded recent excerpts and nextCursor (pass as before). Read exact content/calls via history {agentId?,messageId,field?:content|calls,offset?:UTF8Bytes,bytes?:4..16000}. instructions {}, grants {}, goal {}, job_poll {id,output?,cursor?,tail?,max_output_bytes?} or {ids} (immediate job snapshot; pass nextCursor as cursor to page, without advancing the owner's read position), storage_quota {machineId?} (fixed configured host query), resource_list {}.
Private context tools: tool_output {messageId,activity?:1-based inner Code Mode activity,offset?,limit?} reads your own saved results. recordingTruncated marks an inner result stored only as a preview. note_save {id?,title,content} (title 1..30, content 0..350 Unicode code points; max 10 notes), note_list {}, note_read {id}, note_delete {id}, context_compact {}.
Batch independent inspections with action=batch, arguments={"items":[{"action":"read_file","arguments":{"path":"a"}}]} (1..8 read-only inspections; no nesting/private context mutations). Results retain individual errors and positions. The arguments field contains a JSON object string. Commands and project mutations are unavailable.`,
		Schema: objectSchema(map[string]any{
			"action":    map[string]any{"type": "string"},
			"arguments": map[string]any{"type": "string"},
		}, "action", "arguments"),
	}
}

func decode(encoded string, destination any) error {
	return json.Unmarshal([]byte(encoded), destination)
}

func stringArg(arguments map[string]any, key string) string {
	value, _ := arguments[key].(string)
	return value
}

func boolArg(arguments map[string]any, key string) bool {
	value, _ := arguments[key].(bool)
	return value
}
