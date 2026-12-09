package huggingface

import (
	"context"
	_ "embed"
	"encoding/json"
	"errors"
	"io"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"
	"unicode"
)

const MaxDatasetBytes int64 = 2 << 30

var errDatasetAccount = errors.New("connect a Hugging Face account to use dataset tools")
var commitIDPattern = regexp.MustCompile(`^[a-f0-9]{40,64}$`)

type DatasetFileRef struct {
	Dataset  string `json:"dataset"`
	Revision string `json:"revision"`
	File     string `json:"file"`
}

func (ref *DatasetFileRef) Validate() error {
	if ref.Revision == "" {
		ref.Revision = "main"
	}
	if err := ValidateDataset(ref.Dataset, ref.Revision); err != nil {
		return err
	}
	if !ValidRelativePath(ref.File, false) {
		return errors.New("a literal dataset file path is required")
	}
	return nil
}

func (service *Service) Download(ctx context.Context, ref DatasetFileRef, username string, limit int64, receive func(int64, io.Reader) error) error {
	if username == "" {
		return errDatasetAccount
	}
	if err := ref.Validate(); err != nil {
		return err
	}
	if limit < 1 || limit > MaxDatasetBytes {
		return errors.New("invalid Hugging Face download size limit")
	}
	ctx, token, release, err := service.beginRequestFor(ctx, username)
	if err != nil {
		return err
	}
	defer release()
	address := origin + "/datasets/" + escapedPath(ref.Dataset) + "/resolve/" +
		url.PathEscape(ref.Revision) + "/" + escapedPath(ref.File) + "?download=true"
	response, err := service.get(ctx, address, token)
	if err != nil {
		return err
	}
	defer response.Body.Close()
	if response.ContentLength > limit {
		return errors.New("dataset file exceeds the download size limit")
	}
	return receive(response.ContentLength, io.LimitReader(response.Body, limit+1))
}

type DatasetPublish struct {
	DatasetFileRef
	Message       string `json:"message"`
	CreatePrivate bool   `json:"create_private"`
}

func (input *DatasetPublish) Validate() error {
	if err := input.DatasetFileRef.Validate(); err != nil {
		return err
	}
	if !strings.Contains(input.Dataset, "/") {
		return errors.New("give the full Hugging Face dataset ID: owner/name")
	}
	if input.CreatePrivate && input.Revision != "main" {
		return errors.New("a new private dataset must use the main branch")
	}
	input.Message = strings.TrimSpace(input.Message)
	if input.Message == "" {
		input.Message = "Add dataset file"
	}
	if len(input.Message) > 160 || strings.ContainsFunc(input.Message, unicode.IsControl) {
		return errors.New("commit message must be a single line of up to 160 bytes")
	}
	return nil
}

//go:embed upload_dataset.py
var uploadDataset string

// Publish uses the Hub client on Zentrale, with a staged local file. The
// tool cannot set the endpoint, store the token or forward it to a guest.
func (service *Service) Publish(ctx context.Context, input DatasetPublish, username, filename string) (string, error) {
	if username == "" {
		return "", errDatasetAccount
	}
	if err := input.Validate(); err != nil {
		return "", err
	}
	ctx, token, release, err := service.beginRequestFor(ctx, username)
	if err != nil {
		return "", err
	}
	defer release()

	python := os.Getenv("ZENTRALE_HF_PYTHON")
	if python == "" {
		python = "python3"
	}
	command := exec.CommandContext(ctx, python, "-I", "-c", uploadDataset, filename)
	command.Dir = filepath.Dir(filename)
	command.Env = []string{
		"PATH=" + os.Getenv("PATH"), "HOME=" + command.Dir, "HF_HOME=" + command.Dir,
		"HF_HUB_DISABLE_TELEMETRY=1", "HF_HUB_DISABLE_PROGRESS_BARS=1",
	}
	payload, err := json.Marshal(struct {
		DatasetPublish
		Token string `json:"token"`
	}{input, token})
	if err != nil {
		return "", err
	}
	command.Stdin = strings.NewReader(string(payload))
	output, err := command.Output()
	switch {
	case ctx.Err() != nil:
		return "", ctx.Err()
	case err != nil:
		return "", errors.New("Hugging Face upload failed; check the target, branch and write permissions before retrying")
	}
	commit := strings.TrimSpace(string(output))
	if !commitIDPattern.MatchString(commit) {
		return "", errors.New("Hugging Face did not report a valid commit; check the repository before retrying")
	}
	return origin + "/datasets/" + escapedPath(input.Dataset) + "/commit/" + commit, nil
}
