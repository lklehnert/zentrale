package webapi

import (
	"context"
	"errors"
	"reflect"

	"github.com/graphql-go/graphql"

	"github.com/lklehnert/zentrale/auth"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

func (builder *schemaBuilder) mutations() graphql.Fields {
	server := builder.server
	mutations := graphql.Fields{}
	// User-facing routes must not bypass parent-agent delegation. Internal
	// SubmitInput/Prompt remain available to reviewed spawn/steer actions.
	userInputTarget := func(agentID string) error {
		var record domain.Agent
		if err := server.Store.Load("agent", agentID, &record); err != nil {
			return err
		}
		if record.Role != "main" || record.ParentID != "" {
			return errors.New("send instructions to the main agent; subagents can only be paused or resumed by the user")
		}
		return nil
	}

	mutations["login"] = &graphql.Field{
		Type: graphql.Boolean,
		Args: graphql.FieldConfigArgument{
			"password": &graphql.ArgumentConfig{Type: graphql.NewNonNull(graphql.String)},
			"username": {Type: graphql.String, DefaultValue: auth.DefaultUsername},
		},
		Resolve: func(params graphql.ResolveParams) (any, error) {
			return state(params.Context).login(params.Args["username"].(string), params.Args["password"].(string))
		},
	}

	mutations["setup"] = &graphql.Field{
		Type: graphql.Boolean,
		Args: graphql.FieldConfigArgument{
			"password": &graphql.ArgumentConfig{Type: graphql.NewNonNull(graphql.String)},
			"username": {Type: graphql.String, DefaultValue: auth.DefaultUsername},
			"commitIdentity": &graphql.ArgumentConfig{
				Type: graphql.NewNonNull(builder.input(resourceTypes["commitIdentity"])),
			},
		},
		Resolve: func(params graphql.ResolveParams) (any, error) {
			identity, err := convert[domain.CommitIdentity](params.Args["commitIdentity"])
			if err != nil {
				return false, err
			}

			password := params.Args["password"].(string)
			username := params.Args["username"].(string)
			if err := server.Auth.SetupAccount(username, password, identity); err != nil {
				return false, err
			}

			return state(params.Context).login(username, password)
		},
	}

	mutations["logout"] = &graphql.Field{
		Type: graphql.Boolean,
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			return true, state(params.Context).logout()
		}),
	}

	saveArgs := func(t reflect.Type) graphql.FieldConfigArgument {
		return graphql.FieldConfigArgument{
			"input": &graphql.ArgumentConfig{Type: graphql.NewNonNull(builder.input(t))},
		}
	}

	mutations["saveMachine"] = resourceMutation(builder, func(ctx context.Context, value domain.Machine) (domain.Machine, error) {
		owner, err := savedResourceScope(ctx, value.OwnerID)
		if err != nil {
			return value, err
		}
		value.OwnerID = owner
		return server.Engine.SaveMachine(value)
	})
	mutations["saveProject"] = resourceMutation(builder, server.saveOwnedProject)
	mutations["saveSource"] = resourceMutation(builder, func(ctx context.Context, value domain.Source) (domain.Source, error) {
		user := state(ctx).user
		if user.ID != domain.InitialUserID {
			return value, errors.New("manually managed repository keys belong to the initial account")
		}
		if err := server.projectAccess(user, value.ProjectID, true, true); err != nil {
			return value, err
		}
		if value.ID != "" {
			var existing domain.Source
			if err := server.Store.Load("source", value.ID, &existing); err != nil || existing.ProjectID != value.ProjectID {
				return value, errProjectUnavailable
			}
		}

		return server.Engine.SaveSource(value)
	})
	mutations["saveProvider"] = resourceMutation(builder, func(ctx context.Context, value domain.Provider) (domain.Provider, error) {
		owner, err := savedResourceScope(ctx, value.OwnerID)
		if err != nil {
			return value, err
		}
		value.OwnerID = owner
		return server.Engine.SaveProvider(value)
	})

	mutations["savePool"] = &graphql.Field{
		Type: builder.output(resourceTypes["pool"]),
		Args: scopedArgument(graphql.FieldConfigArgument{
			"yaml":   {Type: graphql.NewNonNull(graphql.String)},
			"poolId": {Type: graphql.String},
		}),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			owner, err := requestedResourceScope(params)
			if err != nil {
				return nil, err
			}
			id, _ := params.Args["poolId"].(string)
			v, err := server.Engine.SavePoolConfigurationFor(owner, id, params.Args["yaml"].(string))

			return mapOf(v), err
		}),
	}

	simple := func(name string, args graphql.FieldConfigArgument, resolve graphql.FieldResolveFn) {
		mutations[name] = &graphql.Field{Type: graphql.Boolean, Args: args, Resolve: authenticated(resolve)}
	}

	strArg := func(names ...string) graphql.FieldConfigArgument {
		args := graphql.FieldConfigArgument{}

		for _, name := range names {
			args[name] = &graphql.ArgumentConfig{Type: graphql.NewNonNull(graphql.String)}
		}

		return args
	}

	deleteArgs := strArg("kind", "id")
	deleteArgs["stopRunning"] = &graphql.ArgumentConfig{Type: graphql.Boolean}
	simple("deleteResource", deleteArgs, func(params graphql.ResolveParams) (any, error) {
		kind, id := params.Args["kind"].(string), params.Args["id"].(string)
		user := state(params.Context).user
		if kind == "pool" {
			err := server.Engine.DeletePoolFor(user, id)
			return err == nil, err
		}
		if err := server.deleteAccess(user, kind, id); err != nil {
			return false, err
		}
		if kind == "project" {
			err := server.Engine.StartProjectMaintenance(id, user.ID, "delete", "", "")
			return err == nil, err
		}
		if kind == "agent" && params.Args["stopRunning"] == true {
			err := server.Engine.StopAndDeleteAgent(id)
			return err == nil, err
		}
		err := server.Engine.Delete(kind, id)
		return err == nil, err
	})
	moveArgs := strArg("projectId")
	moveArgs["machineId"] = &graphql.ArgumentConfig{Type: graphql.String, DefaultValue: ""}
	moveArgs["poolId"] = &graphql.ArgumentConfig{Type: graphql.String, DefaultValue: ""}
	simple("moveProject", moveArgs, func(params graphql.ResolveParams) (any, error) {
		machineID, poolID := params.Args["machineId"].(string), params.Args["poolId"].(string)
		if err := server.requireProjectTargets(state(params.Context).user, []string{machineID}, []string{poolID}); err != nil {
			return false, err
		}
		err := server.Engine.StartProjectMaintenance(params.Args["projectId"].(string), state(params.Context).user.ID, "move", machineID, poolID)
		return err == nil, err
	})
	simple("resetProjectVM", strArg("projectId"), func(params graphql.ResolveParams) (any, error) {
		err := server.Engine.StartProjectMaintenance(params.Args["projectId"].(string), state(params.Context).user.ID, "reset", "", "")
		return err == nil, err
	})

	simple("prompt", strArg("agentId", "text"), func(params graphql.ResolveParams) (any, error) {
		if err := userInputTarget(params.Args["agentId"].(string)); err != nil {
			return nil, err
		}
		return true, server.Engine.PromptContext(params.Context, params.Args["agentId"].(string), params.Args["text"].(string))
	})

	mutations["submitInput"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[domain.AgentInput]()),
		Args: inputAttachmentArgs(),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			if err := userInputTarget(params.Args["agentId"].(string)); err != nil {
				return nil, err
			}
			attachmentIDs := []string{}
			if values, ok := params.Args["attachmentIds"].([]any); ok {
				for _, value := range values {
					attachmentIDs = append(attachmentIDs, value.(string))
				}
			}
			input, err := server.Engine.SubmitInputWithAttachments(
				params.Args["agentId"].(string),
				params.Args["id"].(string),
				params.Args["text"].(string),
				params.Args["mode"].(string),
				attachmentIDs,
			)

			return mapOf(input), err
		}),
	}

	simple("cancelInput", strArg("agentId", "id"), func(params graphql.ResolveParams) (any, error) {
		if err := userInputTarget(params.Args["agentId"].(string)); err != nil {
			return nil, err
		}
		return true, server.Engine.CancelInput(params.Args["agentId"].(string), params.Args["id"].(string))
	})

	for field, control := range map[string]func(string, string) error{
		"resumeInputs": server.Engine.ResumeAgent,
		"stopAgent":    server.Engine.PauseAgent,
	} {
		args := strArg("agentId")
		args["goalId"] = &graphql.ArgumentConfig{Type: graphql.String}
		simple(field, args, func(params graphql.ResolveParams) (any, error) {
			expected, _ := params.Args["goalId"].(string)
			return true, control(params.Args["agentId"].(string), expected)
		})
	}

	simple("cancelGoal", strArg("agentId", "goalId"), func(params graphql.ResolveParams) (any, error) {
		if err := userInputTarget(params.Args["agentId"].(string)); err != nil {
			return nil, err
		}
		return true, server.Engine.CancelGoal(params.Args["agentId"].(string), params.Args["goalId"].(string))
	})

	simple("stopJob", strArg("id"), func(params graphql.ResolveParams) (any, error) {
		return true, server.Engine.StopJob(params.Args["id"].(string))
	})

	simple("renameAgent", strArg("agentId", "name"), func(params graphql.ResolveParams) (any, error) {
		return true, server.Engine.RenameAgent(params.Args["agentId"].(string), params.Args["name"].(string))
	})

	simple("answerQuestion", strArg("id", "answer", "status"), func(params graphql.ResolveParams) (any, error) {
		var question domain.Question
		if err := server.Store.Load("question", params.Args["id"].(string), &question); err != nil {
			return nil, err
		}
		if err := userInputTarget(question.AgentID); err != nil {
			return nil, err
		}
		if question.ApproverUserID != "" && question.ApproverUserID != state(params.Context).user.ID {
			return nil, errors.New("only the connected account's owner can answer this question")
		}
		return true, server.Engine.AnswerQuestion(
			params.Args["id"].(string),
			params.Args["answer"].(string),
			params.Args["status"].(string),
			"",
		)
	})

	simple("trustHostKey", scopedArgument(strArg("publicKey", "trust")), func(params graphql.ResolveParams) (any, error) {
		owner, err := requestedResourceScope(params)
		if err != nil {
			return nil, err
		}
		raw, err := remote.DecodePublicKey(params.Args["publicKey"].(string))
		if err != nil {
			return nil, err
		}

		trust := params.Args["trust"].(string)
		if trust != "trust" && trust != "distrust" {
			return nil, errors.New("trust must be trust or distrust")
		}

		return true, server.Store.SetSSHKeyTrustFor(owner, raw, trust == "trust")
	})
	simple("trustRepositoryHostKey", strArg("sourceId", "host", "publicKey", "previousFingerprint"), func(params graphql.ResolveParams) (any, error) {
		var source domain.Source
		if err := server.Store.Load("source", params.Args["sourceId"].(string), &source); err != nil {
			return nil, errProjectUnavailable
		}
		if err := server.projectAccess(state(params.Context).user, source.ProjectID, true, true); err != nil {
			return nil, err
		}

		err := server.Engine.ConfirmRepositoryHostKey(
			params.Args["sourceId"].(string), params.Args["host"].(string),
			params.Args["publicKey"].(string), params.Args["previousFingerprint"].(string),
		)
		return err == nil, err
	})

	mutations["generateSSHKey"] = &graphql.Field{
		Type: builder.sshKeyType(),
		Args: scopedArgument(graphql.FieldConfigArgument{
			"compatibility": {Type: graphql.Boolean, DefaultValue: false},
		}),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			owner, err := requestedResourceScope(params)
			if err != nil {
				return nil, err
			}
			generate := server.Store.GenerateSSHKeyFor
			if compatible, _ := params.Args["compatibility"].(bool); compatible {
				generate = server.Store.GenerateCompatibleSSHKeyFor
			}
			key, err := generate(owner)
			if err != nil {
				return nil, err
			}

			pub, err := remote.PublicKey(key.X509Data)

			return map[string]any{"id": key.ID, "publicKey": pub}, err
		}),
	}

	simple("renameSSHKey", graphql.FieldConfigArgument{
		"id":   &graphql.ArgumentConfig{Type: graphql.NewNonNull(graphql.Int)},
		"name": &graphql.ArgumentConfig{Type: graphql.NewNonNull(graphql.String)},
	}, func(params graphql.ResolveParams) (any, error) {
		id := params.Args["id"].(int)
		if err := server.manageSSHKey(state(params.Context).user, id); err != nil {
			return false, err
		}
		err := server.Store.RenameSSHKey(id, params.Args["name"].(string))
		if err == nil {
			server.Engine.Emit("resources", "", nil)
		}
		return err == nil, err
	})

	simple("deleteSSHKey", graphql.FieldConfigArgument{
		"id": &graphql.ArgumentConfig{
			Type: graphql.NewNonNull(graphql.Int),
		},
	}, func(params graphql.ResolveParams) (any, error) {
		id := params.Args["id"].(int)
		if err := server.manageSSHKey(state(params.Context).user, id); err != nil {
			return false, err
		}

		return true, server.Store.DropPrivSSHKey(id)
	})

	simple("setCommitIdentity", saveArgs(resourceTypes["commitIdentity"]), func(params graphql.ResolveParams) (any, error) {
		identity, err := convert[domain.CommitIdentity](params.Args["input"])
		if err != nil {
			return false, err
		}

		return true, server.Engine.SaveUserCommitIdentity(state(params.Context).user.ID, identity)
	})

	mutations["testMachine"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[domain.MachineConnectionCheck]()), Args: strArg("id"),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			return mapOf(server.Engine.CheckMachineConnection(params.Context, params.Args["id"].(string))), nil
		}),
	}

	mutations["testPool"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[domain.PoolConnectionCheck]()),
		Args: strArg("id"),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			result, err := server.Engine.CheckPoolConnection(params.Context, params.Args["id"].(string))
			if err != nil {
				return nil, err
			}

			return mapOf(result), nil
		}),
	}

	mutations["prepareAgent"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[domain.MachineConnectionCheck]()), Args: strArg("agentId"),
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			id := params.Args["agentId"].(string)
			if err := server.projectAgentAccess(state(params.Context).user, id, true); err != nil {
				return nil, err
			}
			return mapOf(server.Engine.CheckAgentConnection(params.Context, id)), nil
		}),
	}

	mutations["startEditor"] = &graphql.Field{
		Type: builder.output(reflect.TypeFor[domain.EditorStartResult]()),
		Args: graphql.FieldConfigArgument{
			"projectId": &graphql.ArgumentConfig{Type: graphql.NewNonNull(graphql.String)},
			"agentId":   &graphql.ArgumentConfig{Type: graphql.String, DefaultValue: ""},
		},
		Resolve: authenticated(func(params graphql.ResolveParams) (any, error) {
			session, err := server.Engine.StartEditor(params.Context, params.Args["projectId"].(string), params.Args["agentId"].(string))
			if err == nil {
				err = server.Workbench.Ensure(params.Context)
			}

			result := domain.EditorStartResult{Session: session}

			if err != nil {
				result.Error = err.Error()
				result.HostKey = remote.HostKeyChallenge(err)
			} else {
				server.Engine.Emit("editor", "", session)
			}

			return mapOf(result), nil
		}),
	}

	simple("stopEditor", strArg("projectId", "sessionId"), func(params graphql.ResolveParams) (any, error) {
		err := server.Engine.Editors.Stop(params.Args["projectId"].(string), params.Args["sessionId"].(string))
		if err == nil {
			server.Engine.Emit("editor", "", nil)
		}

		return true, err
	})

	for name, field := range builder.providerMutations() {
		mutations[name] = field
	}

	for name, field := range builder.gitMutations() {
		mutations[name] = field
	}

	for name, field := range builder.huggingFaceMutations() {
		mutations[name] = field
	}

	return mutations
}
