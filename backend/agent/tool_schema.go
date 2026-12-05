package agent

import (
	"encoding/json"

	"github.com/lklehnert/zentrale/domain"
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

func toolsForModel(model domain.LanguageModel) []providers.Tool {
	if model.ContextWindow > 0 && model.ContextWindow < 8192 {
		return []providers.Tool{mainTool()}
	}

	return mainTools()
}

func mainTool() providers.Tool {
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

// Keep frequent operations explicit and typed. The compact dispatcher also
// exposes less common operations without sending the entire catalog each turn.
func mainTools() []providers.Tool {
	return []providers.Tool{
		workspaceInspectionTool(),
		{
			Name: "code_mode",
			Description: "Run JavaScript to combine reviewed tools and print only relevant results, avoiding extra model rounds. " +
				"Group independent repository reads and searches with one tools.inspect_workspace({items}) call. " +
				"Use await tools.exec_command({cmd}), tools.apply_patch({input}), " +
				"tools.update_plan({...}) and other tool actions as tools.<action>({arguments,network?,justification?}). " +
				"Use print(value) or text(value) for model-visible output. Tool results are objects; failures contain error. " +
				"Calls run in invocation order, including Promise.all. No filesystem/network/process access in JavaScript. " +
				"32 calls, 64 KiB code, 16 KB output, 2 minutes of JavaScript excluding tool waits, 10 minutes total. Context changes and recursive code_mode are unavailable.",
			Schema: objectSchema(map[string]any{
				"code": textProperty("JavaScript body; top-level await is supported."),
			}, "code"),
		},
		{
			Name:        "tool_search",
			Description: "Find less common tool actions and their argument forms. Use returned actions through tools.<action> in code_mode or the harness dispatcher.",

			Schema: objectSchema(map[string]any{
				"query": textProperty("Terms such as packages, git, job or machine."),
			}, "query"),
		},
		executionTool(),
		stdinTool(),
		fileReadTool(),
		{
			Name:        "view_image",
			Description: "Inspect a PNG or JPEG as an image with a vision-capable model. Readable files anywhere inside the project VM are supported, including temporary files. Read-only, independently reviewed. Up to 8 MiB and 20 megapixels per image. The next model request can include up to eight viewed images totaling 16 MiB. Process larger sets in successive tool batches.",
			Schema: objectSchema(map[string]any{
				"path":          textProperty("Path to a regular image file. Relative paths start in the project workspace. Absolute paths can refer to any readable file inside the VM."),
				"justification": textProperty("Why this image is needed for the user's task."),
			}, "path", "justification"),
		},
		fileListTool(),
		patchTool(),
		{
			Name:        "steer_agent",
			Description: "Send durable steering to your own subagent in this project, waking a running child or resuming an errored/idle child. Main agents only; never target unrelated agents or approvers. Guidance must stay within the user's existing permissions and scope; it grants no new authorization. Independently reviewed. Reuse id with identical text to retry safely; use a new id for a new instruction. Returns the durable input receipt, not a completion guarantee.",
			Schema: objectSchema(map[string]any{
				"agentId": textProperty("ID of your direct child subagent in the same project."),
				"id":      textProperty("Idempotency key scoped to this parent/child pair: 1–128 letters, digits, underscores or hyphens."),
				"text":    textProperty("Explicit task steering within the original user's scope and permissions. The durable message, including harness provenance, must fit within 100000 bytes."),
			}, "agentId", "id", "text"),
		},
		planTool(),
		{
			Name:        "question_ask",
			Description: "Ask for clarification without ending the turn. Advisory questions default to non-blocking: continue independent authorized work. Use blocking only when a necessary answer or significant user decision is required before any safe next step. Neither mode grants authorization or replaces action approval.",
			Schema: objectSchema(map[string]any{
				"title":   map[string]any{"type": "string", "minLength": 1, "maxLength": 2000},
				"options": map[string]any{"type": "array", "items": map[string]any{"type": "string"}, "maxItems": 10},
				"mode": map[string]any{
					"type": "string", "enum": []string{"advisory", "blocking"}, "default": "advisory",
				},
			}, "title"),
		},
		{
			Name:        "create_goal",
			Description: "Create a persistent goal for the user's task. One unfinished goal per conversation. Preserve the full original scope; this never authorizes new work.",
			Schema: objectSchema(
				map[string]any{
					"objective": textProperty("Concrete objective covering the complete user task."),
				},
				"objective",
			),
		},
		{
			Name:        "get_goal",
			Description: "Read the current persistent goal, its status, review evidence and blocked-audit progress.",
			Schema:      objectSchema(map[string]any{}),
		},
		{
			Name:        "update_goal",
			Description: "Request completion, a genuine blocker, or an explicit user-requested pause. An independent audit verifies the request when the turn ends. For a verified external dependency, include blocker and reason so a matching audit can stop the run without more tool work.",
			Schema: objectSchema(map[string]any{
				"status":  map[string]any{"type": "string", "enum": []string{"complete", "blocked", "paused"}},
				"reason":  textProperty("Evidence for completion, the blocker, or the user's explicit pause request."),
				"blocker": textProperty("For blocked only. Short stable identifier of the external prerequisite that is demonstrably missing, such as windows-target-unavailable."),
			}, "status"),
		},
		mainTool(),
	}
}

func subagentTools() []providers.Tool {
	return []providers.Tool{
		{
			Name:        "spawn_agent",
			Description: "Start a direct subagent for substantial independent work. Explorer and reviewer have read-only tools. Worker can make reviewed changes. Inherits the current provider/model and shared reviewer by default. Reviewed. Retry with identical id and arguments.",
			Schema: objectSchema(map[string]any{
				"id":             textProperty("A unique retry key for this task, 1–128 letters, digits, underscores or hyphens."),
				"name":           textProperty("A short name for the workstream."),
				"task":           textProperty("Delegated work and expected evidence within the user's authorized scope."),
				"agentType":      map[string]any{"type": "string", "enum": []string{"worker", "explorer", "reviewer"}},
				"forkContext":    map[string]any{"type": "boolean", "description": "Include bounded public excerpts from this conversation as reference. Defaults to a focused assignment only."},
				"providerId":     textProperty("Optional configured provider ID."),
				"modelId":        textProperty("Optional configured model ID."),
				"reasoningLevel": textProperty("Optional supported reasoning level."),
			}, "id", "name", "task"),
		},
		{
			Name:        "list_agents",
			Description: "List your own direct subagents, with active agents first. Returns status and a pagination offset. Use inspect_agent for evidence from one child.",
			Schema: objectSchema(map[string]any{
				"limit": integerProperty(1, 50), "offset": integerProperty(0, 1000000),
			}),
		},
		{
			Name:        "wait_agent",
			Description: "Wait for the specified direct children, new input or the deadline. Defaults to any child or report. Use waitFor=all when you need every result together. Failures and questions always return early. Returns each status, not proof of completion.",
			Schema: objectSchema(map[string]any{
				"ids": map[string]any{
					"type": "array", "minItems": 1, "maxItems": 12, "items": map[string]any{"type": "string"},
				},
				"timeout_ms": integerProperty(1, 120000),
				"waitFor":    map[string]any{"type": "string", "enum": []string{"any", "all"}},
			}, "ids"),
		},
		{
			Name:        "close_agent",
			Description: "Request a stop for your own direct subagent and its running jobs. Reviewed. Retains the child's history for inspection or later steering. The receipt confirms a stop request.",
			Schema:      objectSchema(map[string]any{"agentId": textProperty("ID of your direct project subagent.")}, "agentId"),
		},
		{
			Name:        "resume_agent",
			Description: "Resume your own direct subagent after your close_agent request, using the existing task. Reviewed. A user pause requires the user's resume.",
			Schema:      objectSchema(map[string]any{"agentId": textProperty("ID of your direct project subagent.")}, "agentId"),
		},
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
			"Network and exceptional execution are reviewed independently for each call. " +
			"Use inspect_workspace when you only need project file ranges, searches or file listings. Long commands return a jobId. Set interactive=true to keep stdin open, or tty=true for a real terminal. " +
			"Use write_stdin for input or polling. job_wait/job_logs return only unread output with nextCursor.",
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
			"outsideSandbox":   map[string]any{"type": "boolean"},
			"justification":    textProperty("Why exceptional access or network is needed, when applicable."),
		}, "cmd", "timeout_ms"),
	}
}

func stdinTool() providers.Tool {
	return providers.Tool{
		Name: "write_stdin",
		Description: "Send reviewed input to your running interactive job, or poll with empty chars. " +
			"Use its original network setting. Text, control characters and EOF are reviewed against the exact command and sandbox privileges. " +
			"Returns only unread output and nextCursor; no process is relaunched.",
		Schema: objectSchema(map[string]any{
			"id":               textProperty("Job ID returned by exec_command."),
			"chars":            textProperty("UTF-8 input, including newline to submit, or control characters such as \\u0003 for Ctrl+C. At most 16 KB."),
			"eof":              map[string]any{"type": "boolean"},
			"yield_time_ms":    integerProperty(0, 30000),
			"cursor":           textProperty("Optional output continuation cursor; omit to read from your saved position."),
			"max_output_bytes": integerProperty(256, 64000),
			"network":          map[string]any{"type": "boolean"},
			"justification":    textProperty("Why this input is needed."),
		}, "id"),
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

func fileListTool() providers.Tool {
	return providers.Tool{
		Name: "list_files",
		Description: "List names in a remote project directory. " +
			"Prefer exec_command with rg --files for a targeted recursive file search.",
		Schema: objectSchema(map[string]any{
			"path":          textProperty("Directory path, relative to the project or absolute."),
			"machineId":     textProperty("Optional exact assigned job machine to inspect."),
			"justification": textProperty("Reason for this inspection, if needed."),
		}, "path"),
	}
}

func patchTool() providers.Tool {
	return providers.Tool{
		Name: "apply_patch",
		Description: "Edit project files with a focused patch instead of resending whole files. " +
			"Format: *** Begin Patch; *** Add File: path with +lines; " +
			"*** Update File: path with @@ context, space context lines, -old and +new lines; " +
			"optional *** Move to: path; *** Delete File: path; *** End Patch. " +
			"Use one file marker per path with multiple @@ chunks for separate changes. " +
			"Each marker is on its own line. A failed context or invalid path leaves files unchanged.",
		Schema: objectSchema(map[string]any{
			"input":         textProperty("The complete patch in the *** Begin Patch / *** End Patch format."),
			"justification": textProperty("Reason for the change, if needed."),
		}, "input"),
	}
}

func planTool() providers.Tool {
	step := objectSchema(map[string]any{
		"step": textProperty("Concrete task step."),
		"status": map[string]any{
			"type": "string",
			"enum": []string{"pending", "in_progress", "completed"},
		},
	}, "step", "status")

	return providers.Tool{
		Name: "update_plan",
		Description: "Maintain a short persistent plan for a multi-step task. Skip this for simple tasks. " +
			"Mark finished steps completed, keep at most one step in_progress " +
			"and update the plan when the approach changes.",
		Schema: objectSchema(map[string]any{
			"explanation": textProperty("Brief reason for this plan or change."),
			"plan": map[string]any{
				"type": "array", "minItems": 1, "maxItems": 20, "items": step,
			},
		}, "plan"),
	}
}

func inspectTool() providers.Tool {
	return providers.Tool{
		Name: "inspect",
		Description: `Read-only inspection: read_file {path,machineId?,offset?:1-based line,limit?:lines}, list_files {path,machineId?}, history {agentId?,search?,before?,limit?:1..50} returns bounded recent excerpts and nextCursor (pass as before). Read exact content/calls via history {agentId?,messageId,field?:content|calls,offset?:UTF8Bytes,bytes?:4..16000}. instructions {}, grants {}, goal {}, job_status {id}, job_logs {id}, storage_quota {machineId?} (fixed configured host query), resource_list {}.
Private context tools: tool_output {messageId,activity?:1-based inner Code Mode activity,offset?,limit?} reads your own saved results. recordingTruncated marks an inner result stored only as a preview. note_save {id?,title,content} (title 1..30, content 0..350 Unicode code points; max 10 notes), note_list {}, note_read {id}, note_delete {id}, context_clear {}, context_rotate {start}, context_compact {}.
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
