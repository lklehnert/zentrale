package agent

import (
	"context"
	"crypto/sha256"
	_ "embed"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"os"
	"path"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/huggingface"
	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/remote"
)

const datasetFilesTool = "huggingface_dataset_files"
const datasetPublishTool = "huggingface_dataset_publish"

//go:embed scripts/dataset_receive.py
var datasetReceive string

func datasetTools(chat bool) []providers.Tool {
	target := "destination"
	targetHelp := "New project-relative filename in the VM (parent directory must exist)"
	sourceHelp := "Project-relative path to the regular file in the VM"
	if chat {
		targetHelp = "Filename of the attachment to make available in this chat"
		sourceHelp = "Attachment ID from this chat"
	}
	fileRef := func() map[string]any {
		return map[string]any{
			"dataset":  textProperty("Hugging Face dataset repository ID (owner/name)"),
			"revision": textProperty("Branch, tag or commit (defaults to main; publishing requires a branch)"),
			"file":     textProperty("Literal file path inside the dataset repository"),
		}
	}
	download := fileRef()
	download[target] = textProperty(targetHelp)
	publish := fileRef()
	publish["source"] = textProperty(sourceHelp)
	publish["message"] = textProperty("Optional dataset commit message")
	publish["create_private"] = map[string]any{"type": "boolean", "description": "Create a new private dataset. Otherwise the dataset must already exist and may be public."}
	return []providers.Tool{
		{Name: datasetFilesTool, Description: "List files in a Hugging Face dataset with the connected account. Ask the owner to approve access.",
			Schema: objectSchema(map[string]any{
				"dataset":   textProperty("Hugging Face dataset ID (owner/name)"),
				"revision":  textProperty("Branch, tag or commit (defaults to main)"),
				"prefix":    textProperty("Optional directory within the dataset"),
				"cursor":    textProperty("The previous page's nextCursor"),
				"recursive": map[string]any{"type": "boolean"},
			}, "dataset")},
		{Name: domain.HuggingFaceDownloadTool, Description: "Download one file from a Hugging Face dataset with the connected account after owner approval.",
			Schema: objectSchema(download, "dataset", "file", target)},
		{Name: datasetPublishTool, Description: "Publish one file to a Hugging Face dataset with the connected account after owner approval. Can replace the target file.",
			Schema: objectSchema(publish, "dataset", "file", "source")},
	}
}

func (turn *codexTurnProjection) datasetTool(ctx context.Context, name string, args map[string]any) (any, error) {
	engine, record := turn.engine, turn.record
	owner, err := engine.conversationOwner(record)
	if err != nil {
		return nil, err
	}
	hub := engine.HubFor(owner)
	account, err := hub.Status()
	if err != nil {
		return nil, err
	}
	if !account.Connected || account.UserName == "" {
		return nil, errors.New("connect a Hugging Face account in Zentrale settings first")
	}
	ref := huggingface.DatasetFileRef{
		Dataset: stringArg(args, "dataset"), Revision: stringArg(args, "revision"), File: stringArg(args, "file"),
	}
	if ref.Revision == "" {
		ref.Revision = "main"
	}
	if err := huggingface.ValidateDataset(ref.Dataset, ref.Revision); err != nil {
		return nil, err
	}
	details := map[string]any{"hugging_face_account": account.UserName, "dataset": ref.Dataset, "revision": ref.Revision}
	confirm := func(title string) error {
		if err := turn.confirmExternal(ctx, title, details, owner, nil); err != nil {
			return err
		}
		current, err := engine.conversationOwner(record)
		if err != nil {
			return err
		}
		if current != owner {
			return errors.New("the conversation owner changed; request approval again")
		}
		return nil
	}

	if name == datasetFilesTool {
		prefix, cursor := stringArg(args, "prefix"), stringArg(args, "cursor")
		if !huggingface.ValidRelativePath(prefix, true) || len(cursor) > 4096 {
			return nil, errors.New("invalid dataset prefix or pagination cursor")
		}
		details["directory"] = prefix
		if err := confirm("List files in this Hugging Face dataset and share the result with this conversation?"); err != nil {
			return nil, err
		}
		return hub.Files(ctx, huggingface.DatasetFilesRequest{
			Dataset: ref.Dataset, Revision: ref.Revision, Prefix: prefix, Cursor: cursor, Recursive: boolArg(args, "recursive"),
		}, account.UserName)
	}
	if err := ref.Validate(); err != nil {
		return nil, err
	}
	details["dataset_file"] = ref.File

	if name == domain.HuggingFaceDownloadTool {
		destination := stringArg(args, "destination")
		limit := huggingface.MaxDatasetBytes
		if record.ChatOwnerID != "" {
			limit = MaxAttachmentBytes
			if _, err := attachmentFilename(destination); err != nil {
				return nil, err
			}
		} else if !datasetWorkspacePath(destination) {
			return nil, errors.New("enter a project-relative destination outside .git")
		}
		details["destination"] = destination
		if err := confirm("Download this file from Hugging Face and make it available in this conversation's workspace or attachments?"); err != nil {
			return nil, err
		}
		ctx, cancel := context.WithTimeout(ctx, 10*time.Minute)
		defer cancel()
		var result any
		err := hub.Download(ctx, ref, account.UserName, limit, func(size int64, source io.Reader) error {
			if record.ChatOwnerID != "" {
				attachment, err := engine.uploadAttachment(ctx, record.ID, domain.DeliveredAttachmentPrefix+NewID(), destination, size, source)
				if err != nil {
					return errors.New("could not download the complete dataset attachment")
				}
				result = attachment.Delivery()
				return nil
			}
			n, err := engine.receiveDataset(ctx, record, destination, limit, size, source)
			result = map[string]any{"path": destination, "bytes": n}
			return err
		})
		return result, err
	}

	publication := huggingface.DatasetPublish{
		DatasetFileRef: ref, Message: stringArg(args, "message"), CreatePrivate: boolArg(args, "create_private"),
	}
	if err := publication.Validate(); err != nil {
		return nil, err
	}
	source := stringArg(args, "source")
	staged, err := os.MkdirTemp("", "zentrale-dataset-")
	if err != nil {
		return nil, err
	}
	defer os.RemoveAll(staged)
	filename := filepath.Join(staged, "dataset")
	output, err := os.OpenFile(filename, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600)
	if err != nil {
		return nil, err
	}
	digest := sha256.New()
	ctxStage, cancelStage := context.WithTimeout(ctx, 10*time.Minute)
	size, err := engine.stageDataset(ctxStage, record, source, io.MultiWriter(output, digest))
	cancelStage()
	closeErr := output.Close()
	if err := errors.Join(err, closeErr); err != nil {
		return nil, err
	}
	details["source"] = source
	details["bytes"] = size
	details["sha256"] = hex.EncodeToString(digest.Sum(nil))
	details["commit_message"] = publication.Message
	title := "Publish this file to the existing Hugging Face dataset? The dataset may be public and this can replace the file."
	if publication.CreatePrivate {
		title = "Create this private Hugging Face dataset and publish the file to it?"
	}
	if err := confirm(title); err != nil {
		return nil, err
	}
	ctx, cancel := context.WithTimeout(ctx, 20*time.Minute)
	defer cancel()
	turn.engine.setRunState(record.ID, datasetPublishTool, nil)
	return hub.Publish(ctx, publication, account.UserName, filename)
}

func datasetWorkspacePath(filename string) bool {
	if !huggingface.ValidRelativePath(filename, false) {
		return false
	}
	for component := range strings.SplitSeq(filename, "/") {
		if strings.EqualFold(component, ".git") {
			return false
		}
	}
	return true
}

func (engine *Engine) datasetVM(ctx context.Context, record domain.Agent, build func(string) string, transfer func(*remote.Connection, string) error) error {
	connection, machine, project, err := engine.connect(ctx, record)
	if err != nil {
		return err
	}
	defer connection.Close()
	if !remote.BuiltInMicroVMTarget(machine) {
		return errors.New("dataset transfers require the project MicroVM")
	}
	temporary, err := engine.temporaryDirectory(record.ID)
	if err != nil {
		return err
	}
	root := remote.ManagedGuestWorkspace
	if record.TaskWorktreeID != "" {
		root = path.Join(root, remote.TaskWorktreePath(record.TaskWorktreeID))
	}
	command, level, err := engine.sandboxWithRecovery(ctx, connection, machine, remote.Execution{
		AgentID: record.ID, ProjectID: project.ID, Workspace: project.Directory,
		TemporaryDirectory: temporary, TaskWorktreeID: record.TaskWorktreeID,
		TaskCheckoutPath: taskCheckoutPath(project), VMCommand: build(root), ProtocolIO: true,
	}, false)
	if err != nil {
		return err
	}
	if level != remote.SandboxMicroVM {
		return errors.New("dataset transfers require the project MicroVM")
	}
	return transfer(connection, command)
}

func (engine *Engine) receiveDataset(ctx context.Context, record domain.Agent, destination string, limit, size int64, source io.Reader) (int64, error) {
	var count int64
	err := engine.datasetVM(ctx, record, func(root string) string {
		return "exec python3 -I -u -c " + remote.Quote(datasetReceive) + " " + remote.Quote(root) +
			" " + remote.Quote(destination) + " " + strconv.FormatInt(limit, 10)
	}, func(connection *remote.Connection, command string) error {
		process, err := remote.StartProcess(ctx, connection, command)
		if err != nil {
			return err
		}
		defer process.Close()
		digest := sha256.New()
		count, err = io.Copy(io.MultiWriter(process, digest), source)
		if err != nil || count > limit || size >= 0 && count != size || ctx.Err() != nil {
			return errors.New("dataset transfer interrupted or exceeded the download size limit")
		}
		if _, err := process.Write(digest.Sum(nil)); err != nil {
			return err
		}
		if err := process.CloseWrite(); err != nil {
			return err
		}
		ack := make([]byte, len("stored\n"))
		_, err = io.ReadFull(process, ack)
		if err != nil || string(ack) != "stored\n" {
			return errors.New("could not store the dataset file; check that the destination is new and its parent exists")
		}
		return nil
	})
	return count, err
}

func (engine *Engine) stageDataset(ctx context.Context, record domain.Agent, source string, target io.Writer) (int64, error) {
	if record.ChatOwnerID != "" {
		if err := engine.activeChatOwner(record); err != nil {
			return 0, err
		}
		_, data, err := engine.Store.Attachment(record.ID, source)
		if err != nil {
			return 0, errors.New("source attachment not found in this chat")
		}
		n, err := target.Write(data)
		return int64(n), err
	}
	if !datasetWorkspacePath(source) {
		return 0, errors.New("enter a project-relative source outside .git")
	}
	var count int64
	err := engine.datasetVM(ctx, record, func(root string) string {
		return remote.WorkspaceFileCommand(root, source, huggingface.MaxDatasetBytes)
	}, func(connection *remote.Connection, command string) error {
		return streamWorkspaceFile(ctx, connection, command, huggingface.MaxDatasetBytes, func(size int64, file io.Reader) error {
			var err error
			count, err = io.Copy(target, file)
			if err == nil && count != size {
				err = fmt.Errorf("incomplete dataset source file: %w", io.ErrUnexpectedEOF)
			}
			return err
		})
	})
	return count, err
}
