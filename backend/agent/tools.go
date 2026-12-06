package agent

import (
	"context"
	"errors"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/huggingface"
	"github.com/lklehnert/zentrale/providers"
)

type toolPolicy struct {
	Review          toolReview
	RequiresNetwork bool
	CommandLifetime bool
	HideInCodeMode  bool
}

type toolReview uint8

const (
	// The zero value requires approval: adding a tool must not silently opt out.
	reviewRequired toolReview = iota
	reviewNone
	reviewReadSnapshot
	reviewInHandler // The handler supplies tool-specific approval evidence.
)

// One policy catalog drives dispatch, command-lifetime validation and code-mode
// discovery. Native/harness argument decoding remains a transport concern.
var toolPolicies = map[string]toolPolicy{
	"apply_patch":          {},
	"read_file":            {Review: reviewReadSnapshot},
	"view_image":           {Review: reviewInHandler, HideInCodeMode: true},
	"list_files":           {},
	"write_file":           {},
	"delete_file":          {},
	"exec":                 {CommandLifetime: true},
	"python":               {CommandLifetime: true},
	"venv_create":          {CommandLifetime: true},
	"packages_install":     {RequiresNetwork: true, CommandLifetime: true},
	"microvm_info":         {},
	"container":            {CommandLifetime: true},
	"websearch":            {RequiresNetwork: true},
	"webfetch":             {RequiresNetwork: true},
	"github":               {RequiresNetwork: true},
	"huggingface_status":   {Review: reviewNone},
	"huggingface_files":    {RequiresNetwork: true},
	"huggingface_download": {RequiresNetwork: true, CommandLifetime: true},
	"clone_source":         {RequiresNetwork: true, CommandLifetime: true},
	"source_git":           {CommandLifetime: true},
	"machine_list":         {},
	"machine_properties":   {},
	"machine_select":       {},
	"resource_list":        {},
	"storage_list":         {},
	"storage_quota":        {},
	"subagent":             {},
	"spawn_agent":          {},
	"list_agents":          {Review: reviewNone},
	"wait_agent":           {Review: reviewNone},
	"report_to_parent":     {Review: reviewNone},
	"close_agent":          {},
	"resume_agent":         {},
	"steer_agent":          {},
	"inspect_agent":        {},
	"question_answer":      {},
	"write_stdin":          {Review: reviewInHandler},
	"mcp_connect":          {Review: reviewInHandler},
	"mcp_list":             {Review: reviewInHandler},
	"mcp_tools":            {Review: reviewInHandler},
	"mcp_call":             {Review: reviewInHandler},
	"mcp_disconnect":       {Review: reviewInHandler},
	humanizerAction:        {Review: reviewInHandler, HideInCodeMode: true},
	hostedModelAction:      {Review: reviewInHandler},

	workspaceInspectionAction: {Review: reviewInHandler},

	"code_mode":         {Review: reviewNone, HideInCodeMode: true},
	"tool_search":       {Review: reviewNone, HideInCodeMode: true},
	"approval_clarify":  {Review: reviewNone, HideInCodeMode: true},
	"context_clear":     {Review: reviewNone, HideInCodeMode: true},
	"context_rotate":    {Review: reviewNone, HideInCodeMode: true},
	"context_compact":   {Review: reviewNone, HideInCodeMode: true},
	"instructions_read": {Review: reviewNone},
	"update_plan":       {Review: reviewNone},
	"create_goal":       {Review: reviewNone},
	"get_goal":          {Review: reviewNone},
	"update_goal":       {Review: reviewNone},
	"tool_output":       {Review: reviewNone},
	"thread_history":    {Review: reviewNone},
	"teamwork":          {Review: reviewNone},
	"note_save":         {Review: reviewNone},
	"note_list":         {Review: reviewNone},
	"note_read":         {Review: reviewNone},
	"note_delete":       {Review: reviewNone},
	"usage_summary":     {Review: reviewNone},
	"question_ask":      {Review: reviewNone},
	"question_list":     {Review: reviewNone},
	"question_withdraw": {Review: reviewNone},
	"job_status":        {Review: reviewNone},
	"job_logs":          {Review: reviewNone},
	"job_wait":          {Review: reviewNone},
	"job_stop":          {Review: reviewNone},
	"venv_cleanup":      {Review: reviewNone},
}

func requiresCommandTimeout(action string) bool {
	return toolPolicies[action].CommandLifetime
}

func (engine *Engine) dispatch(ctx context.Context, agentRecord domain.Agent, call providers.Call) (any, error) {
	request, err := decodeInteraction(call)
	if err != nil {
		return nil, err
	}
	if request.Action == "microvm_reset" {
		return nil, errors.New("VM reset is a user action in the project menu")
	}
	if boolArg(request.Arguments, "guestRoot") {
		return nil, errors.New("arbitrary guest administration is unavailable to agents; use packages_install for packages")
	}

	policy, exists := toolPolicies[request.Action]
	if !exists {
		return nil, errors.New("unknown action")
	}
	if !subagentAllowsTool(agentRecord, request.Action) || readOnlySubagent(agentRecord) && request.Network {
		return nil, errors.New("this read-only subagent cannot perform the requested action")
	}
	switch request.Action {
	case "spawn_agent", "subagent":
		if !canManageSubagents(agentRecord) {
			return nil, errors.New("only main agents may create their own project subagents")
		}
	case "steer_agent", "close_agent", "resume_agent":
		child, err := engine.directSubagent(agentRecord, stringArg(request.Arguments, "agentId"))
		if err != nil {
			return nil, err
		}
		if request.Action != "close_agent" {
			if _, err := engine.subagentStopForParent(child.ID); err != nil {
				return nil, err
			}
		}
	}

	if err := validateToolArguments(request); err != nil {
		return nil, structuralToolFeedback(ctx, request, err)
	}
	if request.Action != "code_mode" {
		structuralToolFeedback(ctx, request, nil)
	}

	// Reject malformed requests before consulting persisted state or review.
	if policy.Review == reviewRequired || policy.Review == reviewReadSnapshot {
		if policy.RequiresNetwork && !request.Network {
			return nil, errors.New("request network=true for this individual interaction")
		}
		if boolArg(request.Arguments, "outsideSandbox") && request.Justification == "" {
			return nil, errors.New("outsideSandbox requires justification and script inspection")
		}
	}

	// A required question can be asked inside a multi-call batch or code_mode.
	// Do not let later work in that same batch run before its answer. Question
	// inspection/withdrawal and the static tool catalog remain available.
	switch request.Action {
	case "question_list", "question_withdraw", "get_goal", "tool_search":
	default:
		if err := engine.questionGate(agentRecord.ID); err != nil {
			return nil, err
		}
	}

	switch policy.Review {
	case reviewRequired, reviewReadSnapshot:
		if request.Action == "spawn_agent" || request.Action == "subagent" {
			child, found, err := engine.existingSubagentSpawn(agentRecord, subagentSpawnKey(agentRecord, request.Arguments))
			if err != nil {
				return nil, err
			}
			if found {
				return child, nil
			}
		}
		if policy.Review == reviewReadSnapshot {
			result, err := engine.approvedRead(ctx, agentRecord, request.Arguments, request.Justification, request.Network)
			observeProjectToolResult(ctx, request.Action, result)
			return result, err
		}
		if request.Action == "apply_patch" {
			return engine.reviewAndApplyPatch(ctx, agentRecord, request)
		}
		if _, err := engine.approve(ctx, agentRecord, request); err != nil {
			return nil, err
		}
	case reviewNone, reviewInHandler:
		// Local state needs no environmental approval. Interactive input and MCP
		// perform their own context-specific review inside their handlers.
	default:
		return nil, errors.New("invalid tool review policy")
	}

	result, err := engine.runTool(ctx, agentRecord, request)
	observeProjectToolResult(ctx, request.Action, result)
	return result, err
}

func decodeInteraction(call providers.Call) (interaction, error) {
	if call.Name != "harness" {
		return decodeNativeInteraction(call)
	}

	var arguments map[string]any
	if err := decode(stringArg(call.Arguments, "arguments"), &arguments); err != nil || arguments == nil {
		return interaction{}, errors.New("arguments must encode a JSON object")
	}
	if requiresCommandTimeout(stringArg(call.Arguments, "action")) {
		if _, err := commandTimeout(arguments); err != nil {
			return interaction{}, err
		}
	}

	return interaction{
		Action:        stringArg(call.Arguments, "action"),
		Arguments:     arguments,
		Justification: stringArg(call.Arguments, "justification"),
		Network:       boolArg(call.Arguments, "network"),
	}, nil
}

func decodeNativeInteraction(call providers.Call) (interaction, error) {
	arguments := make(map[string]any, len(call.Arguments))

	for key, value := range call.Arguments {
		if key != "justification" && key != "network" {
			arguments[key] = value
		}
	}

	action := call.Name
	requiredArgument := "path"

	switch call.Name {
	case "exec_command":
		action, requiredArgument = "exec", "command"
		if _, err := commandTimeout(arguments); err != nil {
			return interaction{}, err
		}
		arguments["command"] = stringArg(arguments, "cmd")
		delete(arguments, "cmd")

		if _, exists := arguments["yield_time_ms"]; !exists {
			arguments["yield_time_ms"] = float64(10000)
		}

		if _, err := outputInteger(arguments, "yield_time_ms", 10000, 1000, 30000); err != nil {
			return interaction{}, err
		}
	case "read_file":
		if _, exists := arguments["limit"]; !exists {
			arguments["limit"] = float64(200)
		}
	case "list_files", "view_image":
	case workspaceInspectionAction:
		requiredArgument = ""
	case "apply_patch":
		requiredArgument = "input"
	case "update_plan":
		requiredArgument = ""
	case "create_goal":
		requiredArgument = "objective"
	case "get_goal", "update_goal":
		requiredArgument = ""
	case "code_mode":
		requiredArgument = "code"
	case "tool_search":
		requiredArgument = "query"
	case "write_stdin":
		requiredArgument = "id"
	case "steer_agent", "close_agent", "resume_agent":
		requiredArgument = "agentId"
	case "spawn_agent":
		requiredArgument = "id"
	case "list_agents", "wait_agent":
		requiredArgument = ""
	case "question_ask":
		requiredArgument = "title"
	case humanizerAction:
		requiredArgument = ""
	default:
		return interaction{}, errors.New("unknown tool")
	}

	if requiredArgument != "" && stringArg(arguments, requiredArgument) == "" {
		return interaction{}, errors.New(requiredArgument + " is required")
	}

	return interaction{
		Action:        action,
		Arguments:     arguments,
		Justification: stringArg(call.Arguments, "justification"),
		Network:       boolArg(call.Arguments, "network"),
	}, nil
}

// runTool only routes implementations; dispatch owns the authorization pipeline.
func (engine *Engine) runTool(ctx context.Context, agentRecord domain.Agent, request interaction) (any, error) {
	ctx, err := withCommandLifetime(ctx, request)
	if err != nil {
		return nil, err
	}
	arguments := request.Arguments

	switch request.Action {
	case workspaceInspectionAction:
		return engine.inspectWorkspace(ctx, agentRecord, request)
	case "view_image":
		return engine.approvedImage(ctx, agentRecord, request)
	case "write_stdin":
		return engine.writeStdin(ctx, agentRecord, request)
	case "mcp_connect", "mcp_list", "mcp_tools", "mcp_call", "mcp_disconnect":
		return engine.mcpTool(ctx, agentRecord, request)
	case humanizerAction:
		return engine.humanize(ctx, agentRecord, request)
	case hostedModelAction:
		return engine.runHostedModel(ctx, agentRecord, request)
	case "code_mode":
		return engine.runCodeMode(ctx, agentRecord, arguments)
	case "tool_search":
		query := stringArg(arguments, "query")
		if readOnlySubagent(agentRecord) {
			return searchToolCatalogFor(query, func(name string) bool { return subagentAllowsTool(agentRecord, name) }), nil
		}
		if agentRecord.Role != "approver" && engine.humanizerEnabled() {
			return searchToolCatalog(query, humanizerToolHelp), nil
		}
		return searchToolCatalog(query), nil
	case "instructions_read":
		return engine.ownInstructions(agentRecord)
	case "approval_clarify":
		return engine.clarifyApprovalContext(ctx, agentRecord, arguments)
	case "update_plan":
		return engine.updatePlan(agentRecord, arguments)
	case "create_goal", "get_goal", "update_goal":
		return engine.goalTool(agentRecord, request.Action, arguments)
	case "tool_output":
		return engine.toolOutput(agentRecord, arguments)
	case "note_save", "note_list", "note_read", "note_delete":
		return engine.note(agentRecord, request.Action, arguments)
	case "usage_summary":
		return engine.Store.UsageSummary(agentRecord.ID)
	case "context_clear", "context_rotate", "context_compact":
		return engine.manageContext(ctx, agentRecord, request.Action, arguments)
	case "question_ask", "question_list", "question_withdraw":
		return engine.question(agentRecord, request.Action, arguments)
	case "job_status", "job_logs", "job_wait", "job_stop":
		return engine.jobToolArguments(ctx, agentRecord, request.Action, arguments)
	case "venv_cleanup":
		return engine.cleanupVenv(agentRecord, stringArg(arguments, "id"))
	case "list_files", "write_file", "delete_file", "apply_patch":
		if request.Action != "list_files" {
			engine.invalidate(agentRecord.ID)
		}

		return engine.file(ctx, agentRecord, request.Action, arguments, false, false)
	case "exec":
		timeout, err := commandTimeout(arguments)
		if err != nil {
			return nil, err
		}
		yield, err := outputInteger(
			arguments,
			"yield_time_ms",
			int(foregroundCommandLimit.Milliseconds()),
			1000,
			int(foregroundCommandLimit.Milliseconds()),
		)
		if err != nil {
			return nil, err
		}

		outputLimit, err := outputInteger(arguments, "max_output_bytes", 8000, 256, 64000)
		if err != nil {
			return nil, err
		}
		workdir, err := projectRelativeDirectory(arguments, "workdir")
		if err != nil {
			return nil, err
		}

		return engine.executeRemote(ctx, agentRecord, executionRequest{
			Timeout:        timeout,
			MachineID:      stringArg(arguments, "machineId"),
			GPU:            boolArg(arguments, "gpu"),
			Background:     boolArg(arguments, "background"),
			Command:        stringArg(arguments, "command"),
			Workdir:        workdir,
			Network:        request.Network,
			OutsideSandbox: boolArg(arguments, "outsideSandbox"),
			YieldTime:      time.Duration(yield) * time.Millisecond,
			Interactive:    boolArg(arguments, "interactive"),
			TTY:            boolArg(arguments, "tty"),
			OutputBytes:    outputLimit,
		})
	case "packages_install":
		return engine.installPackages(ctx, agentRecord, arguments)
	case "microvm_info":
		return engine.microVMTool(ctx, agentRecord, request.Action)
	case "python":
		return engine.runPython(ctx, agentRecord, arguments, request.Network)
	case "venv_create":
		return engine.createVenv(ctx, agentRecord, arguments, request.Network)
	case "container":
		return engine.runContainer(ctx, agentRecord, request)
	case "websearch":
		return searchPublicWeb(ctx, chatWebClient, stringArg(arguments, "query"), boolArg(arguments, "exact"))
	case "webfetch":
		return engine.research(ctx, agentRecord, stringArg(arguments, "url"), boolArg(arguments, "raw"))
	case "github":
		return engine.github(ctx, agentRecord, arguments)
	case "huggingface_status", "huggingface_files":
		owner, err := engine.conversationOwner(agentRecord)
		if err != nil {
			return nil, err
		}
		hub := engine.HubFor(owner)
		if request.Action == "huggingface_status" {
			return hub.Status()
		}

		var input huggingface.DatasetFilesRequest
		if err := decodeDatasetArguments(arguments, &input); err != nil {
			return nil, err
		}

		return hub.Files(ctx, input)
	case "huggingface_download":
		return engine.downloadDataset(ctx, agentRecord, arguments)
	case "clone_source":
		return engine.cloneSource(ctx, agentRecord, stringArg(arguments, "sourceId"))
	case "source_git":
		return engine.sourceGitTool(ctx, agentRecord, request)
	case "machine_list":
		return engine.listProjectMachines(agentRecord, arguments)
	case "machine_properties":
		return engine.listMachineProperties(agentRecord)
	case "resource_list":
		project, err := engine.project(agentRecord)
		if err != nil {
			return nil, err
		}

		return engine.Remote.ResourceState(project)
	case "storage_list":
		return engine.storageList(ctx, agentRecord)
	case "storage_quota":
		return engine.storageQuota(ctx, agentRecord, arguments)
	case "machine_select":
		return engine.selectProjectMachine(ctx, agentRecord, stringArg(arguments, "machineId"))
	case "subagent", "spawn_agent":
		return engine.spawn(agentRecord, arguments)
	case "list_agents":
		return engine.listSubagents(ctx, agentRecord, arguments)
	case "wait_agent":
		return engine.waitForSubagents(ctx, agentRecord, arguments)
	case "report_to_parent":
		return engine.reportToParent(agentRecord, arguments)
	case "close_agent":
		return engine.closeSubagent(agentRecord, arguments)
	case "resume_agent":
		return engine.resumeSubagent(agentRecord, arguments)
	case "steer_agent":
		return engine.steerChildAgent(agentRecord, arguments)
	case "inspect_agent":
		return engine.inspectChildAgent(agentRecord, stringArg(arguments, "agentId"), arguments)
	case "thread_history":
		return engine.threadHistory(agentRecord, arguments)
	case "teamwork":
		return engine.teamwork(agentRecord, arguments)
	case "question_answer":
		return engine.answerChildQuestion(agentRecord, arguments)
	default:
		return nil, errors.New("unknown action")
	}
}
